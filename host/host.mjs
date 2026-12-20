import { Files, fileCalls } from './files.mjs';
import { Streams, streamCalls } from './streams.mjs';

export const EAGAIN = 11n;
export const EBADF = 9n;
export const EINVAL = 22n;
export const ENOSYS = 38n;
export const ENOTTY = 25n;

export const ABORT_KINDS = ['abort', 'stack overflow', 'heap overflow', 'type overflow', 'table overflow'];

const scratch = new DataView(new ArrayBuffer(8));

function split(value) {
  scratch.setFloat64(0, Math.abs(value));
  const bits = scratch.getBigUint64(0);
  const exponent = Number(bits >> 52n);
  const fraction = bits & 0xfffffffffffffn;
  const mantissa = exponent === 0 ? fraction : fraction | (1n << 52n);
  return [value < 0 ? -mantissa : mantissa, (exponent === 0 ? 1 : exponent) - 1075];
}

export function fused(a, b, c, precision, lowest, highest) {
  if (!Number.isFinite(a) || !Number.isFinite(b) || Number.isNaN(c) || a === 0 || b === 0) return a * b + c;
  if (!Number.isFinite(c)) return c;
  const [first, firstScale] = split(a);
  const [second, secondScale] = split(b);
  const [third, thirdScale] = split(c);
  const scale = Math.min(firstScale + secondScale, thirdScale);
  const exact =
    ((first * second) << BigInt(firstScale + secondScale - scale)) + (third << BigInt(thirdScale - scale));
  if (exact === 0n) return c === 0 ? a * b + c : 0;
  let size = exact < 0n ? -exact : exact;
  const length = size.toString(2).length;
  const unit = Math.max(length - precision + scale, lowest);
  const dropped = unit - scale;
  if (dropped > 0) {
    const rest = size & ((1n << BigInt(dropped)) - 1n);
    const half = 1n << BigInt(dropped - 1);
    size >>= BigInt(dropped);
    if (rest > half || (rest === half && (size & 1n) === 1n)) size += 1n;
  } else {
    size <<= BigInt(-dropped);
  }
  const top = size.toString(2).length - 1 + unit;
  const result = top > highest ? Infinity : Number(size) * 2 ** unit;
  return exact < 0n ? -result : result;
}

const SPLITTER = 134217729;
const LEAST_QUICK = 2 ** -400;
const MOST_QUICK = 2 ** 400;

export function fusedDouble(a, b, c) {
  const first = Math.abs(a);
  const second = Math.abs(b);
  const third = Math.abs(c);
  if (!(first > LEAST_QUICK && first < MOST_QUICK && second > LEAST_QUICK && second < MOST_QUICK
    && third < MOST_QUICK && (third > LEAST_QUICK || c === 0))) return fused(a, b, c, 53, -1074, 1023);
  const product = a * b;
  let wide = SPLITTER * a;
  const aHigh = wide - (wide - a);
  const aLow = a - aHigh;
  wide = SPLITTER * b;
  const bHigh = wide - (wide - b);
  const bLow = b - bHigh;
  const productRest = ((aHigh * bHigh - product) + aHigh * bLow + aLow * bHigh) + aLow * bLow;
  const sum = product + c;
  let part = sum - product;
  const sumRest = (product - (sum - part)) + (c - part);
  let odd = sumRest + productRest;
  part = odd - sumRest;
  const lost = (sumRest - (odd - part)) + (productRest - part);
  if (lost !== 0) {
    scratch.setFloat64(0, odd);
    const low = scratch.getUint32(4);
    if ((low & 1) === 0) {
      if ((lost > 0) === (odd > 0)) {
        scratch.setUint32(4, low + 1);
      } else {
        if (low === 0) scratch.setUint32(0, scratch.getUint32(0) - 1);
        scratch.setUint32(4, low - 1);
      }
      odd = scratch.getFloat64(0);
    }
  }
  return sum + odd;
}

export class ExitStatus extends Error {
  constructor(status) {
    super(`exit ${status}`);
    this.status = status;
  }
}

export class Aborted extends Error {
  constructor(kind) {
    super(`aborted: ${ABORT_KINDS[kind] ?? kind}`);
    this.kind = kind;
  }
}

export class Unsupported extends Error {
  constructor(text) {
    super(`unsupported: ${text}`);
    this.text = text;
  }
}

const STAYS = new Set(['clock_gettime', 'getrandom', 'exit_group', 'exit', 'sched_yield', 'sched_getaffinity', 'getpid',
  'gettid', 'gettimeofday', 'nanosleep', 'clock_nanosleep']);
const BY_DESCRIPTOR = new Set(['write', 'read', 'readv', 'writev', 'preadv', 'pwritev', 'pread64', 'pwrite64',
  'ioctl_tiocgwinsz', 'ioctl_tcgets', 'ioctl_fionread', 'ioctl_fionbio', 'fcntl_getfl', 'lseek', 'fstat', 'ftruncate',
  'fsync', 'fdatasync', 'getdents64', 'fchdir']);

export function createHost(io, options = {}) {
  let memory = options.memory ?? null;
  const processors = options.spawn ? Math.max(1, Math.min(64, options.processors ?? 1)) : 1;
  let nonblocking = false;
  const noWait = options.stdin === 'nowait';
  const programArguments = options.args ?? ['program'];
  const variables = Array.isArray(options.env)
    ? options.env
    : Object.entries(options.env ?? {}).map(([name, value]) => `${name}=${value}`);
  const missing = new Set();
  const decoder = new TextDecoder();

  const bytes = (pointer, size) => new Uint8Array(memory.buffer, Number(pointer & 0xffffffffn), Number(size));
  const view = () => new DataView(memory.buffer);
  const at = (pointer) => Number(pointer & 0xffffffffn);
  const files = new Files(options.files ?? {}, options.onFile ?? (() => {}));
  for (const folder of options.folders ?? []) files.addFolder(folder);
  const streams = new Streams(files);
  const access = { bytes, view, at, describe: (fd) => streams.describe(fd) };
  const stream = streamCalls(streams, access, io);

  function vectored(buffers, count, move) {
    let total = 0n;
    for (let index = 0; index < Number(count); index += 1) {
      const entry = at(buffers) + index * 16;
      const pointer = view().getBigUint64(entry, true);
      const size = view().getBigUint64(entry + 8, true);
      if (size === 0n) continue;
      const moved = move(pointer, size);
      if (moved < 0n) return total > 0n ? total : moved;
      total += moved;
      if (moved < size) break;
    }
    return total;
  }

  const sys = {
    write(fd, pointer, size) {
      return stream.write(fd, bytes(pointer, size).slice());
    },
    report(pointer, size) {
      return stream.write(2n, bytes(pointer, size).slice());
    },
    read(fd, pointer, size) {
      if (files.has(Number(fd))) return files.read(Number(fd), bytes(pointer, size));
      const source = streams.get(Number(fd));
      if (source && source.kind === 'reader') {
        const chunk = streams.take(Number(fd), Number(size));
        if (!(chunk instanceof Uint8Array)) return chunk;
        bytes(pointer, BigInt(chunk.length)).set(chunk);
        return BigInt(chunk.length);
      }
      if (!source || source.kind !== 'in') return -EBADF;
      if (size === 0n) return 0n;
      const got = io.read(Number(size), !nonblocking && !noWait);
      if (got === null) return noWait ? 0n : -EAGAIN;
      bytes(pointer, BigInt(got.length)).set(got);
      return BigInt(got.length);
    },
    readv(fd, buffers, count) {
      return vectored(buffers, count, (pointer, size) => sys.read(fd, pointer, size));
    },
    writev(fd, buffers, count) {
      return vectored(buffers, count, (pointer, size) => sys.write(fd, pointer, size));
    },
    preadv(fd, buffers, count, offset) {
      let position = offset;
      return vectored(buffers, count, (pointer, size) => {
        const moved = sys.pread64(fd, pointer, size, position);
        if (moved > 0n) position += moved;
        return moved;
      });
    },
    pwritev(fd, buffers, count, offset) {
      let position = offset;
      return vectored(buffers, count, (pointer, size) => {
        const moved = sys.pwrite64(fd, pointer, size, position);
        if (moved > 0n) position += moved;
        return moved;
      });
    },
    open(path, flags, mode, size) {
      return sys.openat(0xffffff9cn, path, flags, mode, size);
    },
    clock_gettime(clock, pointer) {
      const nanos = Number(clock) === 0 ? io.realtime() : io.monotonic();
      const data = view();
      data.setBigInt64(at(pointer), nanos / 1000000000n, true);
      data.setBigInt64(at(pointer) + 8, nanos % 1000000000n, true);
      return 0n;
    },
    poll(pointer, count, timeout) {
      const data = view();
      const wait = Number(BigInt.asIntN(32, timeout));
      let ready = 0;
      let wantsInput = false;
      for (let index = 0; index < Number(count); index += 1) {
        const entry = at(pointer) + index * 8;
        const fd = data.getInt32(entry, true);
        const events = data.getInt16(entry + 4, true);
        let seen = 0;
        const source = streams.get(fd);
        if (source && source.kind === 'in') {
          if (events & 1) wantsInput = true;
        } else if (fd >= 0) {
          seen = streams.ready(fd, events, () => false);
        }
        data.setInt16(entry + 6, seen, true);
        if (seen) ready += 1;
      }
      if (wantsInput) {
        const has = io.waitInput(ready > 0 ? 0 : wait);
        if (has) {
          for (let index = 0; index < Number(count); index += 1) {
            const entry = at(pointer) + index * 8;
            const source = streams.get(data.getInt32(entry, true));
            if (source && source.kind === 'in' && (data.getInt16(entry + 4, true) & 1)) {
              if (data.getInt16(entry + 6, true) === 0) ready += 1;
              data.setInt16(entry + 6, data.getInt16(entry + 6, true) | 1, true);
            }
          }
        }
      } else if (ready === 0 && wait > 0) {
        io.sleep(BigInt(wait) * 1000000n);
      }
      return BigInt(ready);
    },
    ppoll(pointer, count, timespec) {
      let timeout = 0xffffffffn;
      if (timespec !== 0n) {
        const data = view();
        const nanos = data.getBigInt64(at(timespec), true) * 1000000000n + data.getBigInt64(at(timespec) + 8, true);
        timeout = (nanos + 999999n) / 1000000n;
      }
      return sys.poll(pointer, count, timeout);
    },
    getrandom(pointer, size) {
      io.random(bytes(pointer, size));
      return size;
    },
    exit_group(status) {
      throw new ExitStatus(Number(status & 0xffn));
    },
    exit(status) {
      throw new ExitStatus(Number(status & 0xffn));
    },
    ioctl_tiocgwinsz(fd, request, pointer) {
      if (!streams.has(Number(fd))) return -EBADF;
      if (!stream.terminal(fd)) return -ENOTTY;
      const size = io.size();
      if (size === null) return -ENOTTY;
      const data = view();
      data.setUint16(at(pointer), size.rows, true);
      data.setUint16(at(pointer) + 2, size.columns, true);
      data.setUint16(at(pointer) + 4, 0, true);
      data.setUint16(at(pointer) + 6, 0, true);
      return 0n;
    },
    ioctl_tcgets(fd, request, pointer) {
      if (!streams.has(Number(fd))) return -EBADF;
      if (!stream.terminal(fd)) return -ENOTTY;
      if (io.size() === null) return -ENOTTY;
      bytes(pointer, 36n).fill(0);
      return 0n;
    },
    ioctl_fionread(fd, request, pointer) {
      const source = streams.get(Number(fd));
      if (!source || source.kind !== 'in') return -EBADF;
      view().setInt32(at(pointer), io.pending(), true);
      return 0n;
    },
    ioctl_fionbio(fd, request, pointer) {
      const source = streams.get(Number(fd));
      if (!source || source.kind !== 'in') return 0n;
      nonblocking = view().getInt32(at(pointer), true) !== 0;
      return 0n;
    },
    fcntl_getfl(fd) {
      if (!streams.has(Number(fd))) return -EBADF;
      const source = streams.get(Number(fd));
      return nonblocking && source && source.kind === 'in' ? 0o4002n : 2n;
    },
    sched_yield() {
      return 0n;
    },
    sched_getaffinity(pid, size, pointer) {
      if (size < 8n) return -EINVAL;
      const mask = bytes(pointer, 8n);
      mask.fill(0);
      for (let index = 0; index < processors; index += 1) mask[index >> 3] |= 1 << (index & 7);
      return 8n;
    },
    getpid() {
      return 1n;
    },
    gettid() {
      return 1n;
    },
    ...fileCalls(files, access),
    ...stream.calls,
  };

  const rattle = {
    abort(kind) {
      throw new Aborted(kind);
    },
    trap(pointer, size) {
      const text = decoder.decode(new Uint8Array(memory.buffer, pointer >>> 0, size >>> 0).slice());
      throw new Unsupported(text);
    },
    remainder(a, b) {
      return a % b;
    },
    fused(a, b, c) {
      return fusedDouble(a, b, c);
    },
    fused_single(a, b, c) {
      return fused(a, b, c, 24, -149, 127);
    },
    spawn(entry, argument, region, size) {
      return options.spawn ? options.spawn(entry, argument, region, size) : 0;
    },
  };

  const untouched = (fd) => fd >= 0 && fd <= 2 && options.untouched(fd);

  function stays(name, args) {
    if (STAYS.has(name)) return true;
    if (name === 'report') return untouched(2);
    if (BY_DESCRIPTOR.has(name)) return untouched(Number(BigInt.asIntN(32, args[0])));
    if (name === 'poll' || name === 'ppoll') {
      const data = view();
      for (let index = 0; index < Number(args[1]); index += 1) {
        const fd = data.getInt32(at(args[0]) + index * 8, true);
        if (fd >= 0 && !untouched(fd)) return false;
      }
      return true;
    }
    if (name === 'select' || name === 'pselect6') return args[0] <= 3n && untouched(0) && untouched(1) && untouched(2);
    return false;
  }

  function imports(module) {
    const table = {};
    for (const entry of WebAssembly.Module.imports(module)) {
      if (entry.module !== 'sys') continue;
      const handler = sys[entry.name];
      if (handler && options.remote) {
        table[entry.name] = (...args) => (stays(entry.name, args) ? handler(...args) : options.remote(entry.name, args));
      } else if (handler) {
        table[entry.name] = handler;
      } else {
        table[entry.name] = () => {
          if (!missing.has(entry.name)) {
            missing.add(entry.name);
            io.stderr(new TextEncoder().encode(`rattle-wasm host: system call ${entry.name} is not provided\n`));
          }
          return -ENOSYS;
        };
      }
    }
    return memory ? { rattle, sys: table, env: { memory } } : { rattle, sys: table };
  }

  function writeInputs(instance) {
    const bounds = instance.exports.rattle_inputs;
    const map = instance.exports.rattle_map;
    if (!bounds || !map) return;
    const encoder = new TextEncoder();
    const texts = [...programArguments, ...variables].map((text) => encoder.encode(`${text}\0`));
    const argumentBytes = texts.slice(0, programArguments.length).reduce((sum, text) => sum + text.length, 0);
    const stringBytes = texts.reduce((sum, text) => sum + text.length, 0);
    const pointersAt = (stringBytes + 7) & ~7;
    const argvBytes = 8 * (programArguments.length + 1);
    const envpBytes = 8 * (variables.length + 1);
    const base = Number(map(BigInt(pointersAt + argvBytes + envpBytes)));
    if (base === 0) return;
    const data = view();
    const target = new Uint8Array(memory.buffer);
    let offset = base;
    let slot = base + pointersAt;
    texts.forEach((text, index) => {
      if (index === programArguments.length) slot += 8;
      target.set(text, offset);
      data.setBigUint64(slot, BigInt(offset), true);
      offset += text.length;
      slot += 8;
    });
    const starts = [
      base,
      base + argumentBytes,
      base + stringBytes,
      base + pointersAt,
      base + pointersAt + argvBytes,
      base + pointersAt + argvBytes + envpBytes,
    ];
    starts.forEach((start, index) => data.setBigUint64(bounds.value + index * 8, BigInt(start), true));
  }

  function bind(instance) {
    memory = instance.exports.memory ?? memory;
    if (instance.exports.rattle_init) instance.exports.rattle_init();
    writeInputs(instance);
  }

  return { imports, bind, missing, files, streams, calls: sys };
}

function stopped(error) {
  if (error instanceof ExitStatus) return { status: error.status, reason: 'exit' };
  if (error instanceof Aborted) return { status: 132, reason: error.message };
  if (error instanceof Unsupported) return { status: 133, reason: error.message };
  if (error instanceof RangeError && /call stack|recursion/i.test(error.message)) {
    return { status: 132, reason: 'aborted: stack overflow (the engine\'s own stack)' };
  }
  if (error instanceof WebAssembly.RuntimeError) return { status: 133, reason: `trap: ${error.message}`, error };
  throw error;
}

export function run(instance, host) {
  host.bind(instance);
  try {
    return { status: instance.exports._start() & 0xff, reason: 'returned' };
  } catch (error) {
    return stopped(error);
  }
}

export function runThread(instance, job) {
  try {
    instance.exports.rattle_thread(job.entry, job.argument, job.region, job.bytes);
    return null;
  } catch (error) {
    return stopped(error);
  }
}
