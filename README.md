# rattle-wasm

**Run Anthropic's [Rattle](https://github.com/anthropics/rattle) in a browser tab. A WebAssembly backend for Rattle's compiler, with a Minecraft-like game compiled by it that you can play right now.**

**[▶ Play the game in your browser](https://mikamika06.github.io/rattle-wasm/)** · [The game's source](https://github.com/mikamika06/lanternwold) · [How it was tested](docs/TESTING.md)

![Lanternwold, the game the page runs: digging, placing a lantern, then a flight through the lantern trees from dusk to dawn](https://raw.githubusercontent.com/mikamika06/lanternwold/main/media/lanternwold.gif)

- **Rattle outside Linux.** Rattle targets only x86-64 Linux. rattle-wasm compiles Rattle programs to WebAssembly modules that run in a browser tab and under Node.
- **A real program, unchanged.** A game of more than 6,000 lines compiles with no source changes into a 276 KB module and prints the same frame hash as the native build.
- **Checked against upstream.** 643 of upstream's 754 test programs agree with upstream's own interpreter, and 62 more give the result their build file declares.
- **Threads and coroutines.** Each thread is a worker on one shared memory. The game renders on up to eight.

Started outside the Rattle project. The backend is new and unverified: no proof covers the code it produces.
Unofficial, not affiliated with or endorsed by Anthropic.

**What works today.** The generator, built by Rattle's own compiler, compiles Rattle programs to
WebAssembly modules that run under Node and in a browser tab. Checked by running, on 19 December 2026 with
the compiler that upstream's `bootstrap.sh` builds from the release of 17 December 2026:

- All 26 programs of upstream's `tests/first_programs` print what upstream's interpreter prints and what
  their `expected.txt` holds, and end the same way.
- Thirteen programs written for this purpose (`tests/rattle/`: integers, 128-bit integers, floats,
  aggregates, passing aggregates to functions, dispatch, collections, statics, a panic, a stack overflow,
  threads, coroutines, generic functions that call themselves at growing types) agree with the
  interpreter.
- Of the 122 programs in upstream's `tests/programs`, 103 agree with the interpreter, 28 of them with
  threads and 5 with coroutines, and 9 more, which upstream does not interpret, give the status and
  output that their `BUILD.bazel` declares; 1 calls C; 4 need a network or a signal; 5 have no test
  upstream (four write files, and three of those pass the checks of `scripts/files.sh` on files in the
  host's memory; one prints from two threads in any order).
- Of the 606 programs in upstream's other test folders (`tests/library` with 245, `tests/dialect` with
  161, `tests/language` with 113 and fourteen smaller folders), 514 agree with the interpreter, 29 of
  them with threads and 30 with coroutines, and 53 more give what their `BUILD.bazel` declares. Of the
  other 39, 22 call C, 3 hold a value larger than the 4 GiB of a module's memory and 1 asks for 5 GiB,
  6 need a network, a signal or a limit, 1 needs its standard input and output to be files, 4 need build
  steps that the test script does not do, and 2 have no test upstream.
  [docs/TESTING.md](docs/TESTING.md) names each.
- A game of about 6,200 lines in four crates, [lanternwold](https://github.com/mikamika06/lanternwold),
  compiles unchanged and prints the frame hash that its repository pins (`frames 449 combined
  7d14545183a052c7`), on one thread and on four; it draws to the canvas terminal of the page here in
  headless Chromium, takes keys, and leaves with status 0.

**Play it in a browser:** https://mikamika06.github.io/rattle-wasm/. That page runs the game compiled by
Rattle's compiler to MIR and by rattle-wasm (a new, unverified community backend) to WebAssembly. No
proof has been checked for the game in this build. The page draws the game's raw frames to a canvas,
sends key presses and releases, and has touch controls; the game renders on up to eight threads, each a
worker on one shared memory; the page shows the module's sha256, the game commit, the compiler's sha256
and the commit of this repository it was built from. `scripts/site.sh` rebuilds the same module from the
game's public commit and the [released
toolchain](https://github.com/mikamika06/rattleup/releases/tag/rattle-3237c1496); the workflow in
`.github/workflows/pages.yml` runs it on each push. Open tasks: [help
wanted](https://github.com/mikamika06/rattle-wasm/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22).

What does not work: sockets, foreign functions, and the constructs marked "trap" below.
Threads need a host with shared memory: Node, or a page that is cross-origin isolated. Files and pipes
exist only in the host's memory, one set for all the threads of a program: the game's save uses them,
upstream's file programs pass the checks of `scripts/files.sh` against them, and upstream's `tests/files`
prints what its test expects. The generator does little optimization of its own:
after `wasm-opt -O3` with wider inlining the game renders a frame on one thread 1.5 to 1.6 times slower
than with upstream's optimized x86-64 code ([docs/TESTING.md](docs/TESTING.md)).

**Proofs.** This backend is not verified. It does not need to be: Rattle's proofs of a program's contracts
and memory safety are stated over MIR and remain true of the program; what a new backend lacks is the
backend-correctness theorem that links MIR to the emitted code.

## Support matrix

"Host test" means a test in `tests/*.rs` that runs the emitted module under Node, with the generator built
by cargo against the stand-ins. "Real program" means that the construct was lowered in at least one program
that Rattle compiled and whose output and exit status equal the interpreter's; the counts are in
[docs/census.tsv](docs/census.tsv). It does not show that every such instance ran. A construct marked
"trap" compiles to a call of the `rattle.trap` import with a message, and the build report lists it.

| MIR | Lowering | Host test | Real program |
|---|---|---|---|
| Integers of 8 to 64 bits: arithmetic in every mode, shifts, rotates, comparisons, bit counts, byte swap, bit reversal | written | yes | yes |
| Integers of 128 bits: add, subtract, multiply, divide, shifts, bit operators, bit counts, byte swap, bit reversal, comparisons, casts to and from smaller integers | written | yes | yes |
| Integers of 128 bits: saturating sum and product, checked product of signed values, casts from floats and from signed values to floats | trap | no | no |
| `BitDeposit`, `BitExtract`, `CarrylessMul` | trap | no | no |
| Floats: arithmetic, comparisons, square root, rounding to a whole number, casts | written | yes | yes |
| Floats: remainder through an import, `Min`, `Max`, `Minimum`, `Maximum`, `IsNan`, `Canonical` | written | yes | the remainder yes; the others no: upstream's library does them in its own code |
| `MulAdd`, fused: the host computes it exactly and rounds once | written | yes | yes |
| Locals, `Cond`, `Switch` (also on a 128-bit value), `Block`, `Loop`, `Exit`, `Return` | written | yes | yes |
| Calls, calls through a function pointer | written | yes | yes |
| Structs, enums, arrays through linear memory with upstream's layouts (`Construct`, `Extract`, `VariantOf`, places, `Load`, `Store`) | written | yes | yes |
| `WithStorage`, `AddressOf`, pointer intrinsics | written | yes | yes, `Addr` and `WithAddr`; `Offset` and `Distance` no |
| Statics, thread-locals (a block for each thread) and constant data | written | yes | yes |
| Arguments and environment variables, written by the host before the program starts | written | yes | yes, by the game |
| Bulk copies, fills and comparisons of bytes | written | yes | yes |
| Overflowing and widening arithmetic (`Intrinsic::Wide`) | written | yes | yes |
| `Select`, `Transmute`, `Repeat` | written | yes | yes |
| Funnel shifts of 8 to 64 bits | written | yes | no |
| Generic functions, by one copy for each list of type arguments; at most 1,024 copies that a function asks for of itself | written | yes | yes |
| `dyn`: method calls through tables that list every witness of the program | written | yes | yes |
| `dyn`: `IsSame` and `WithWitness` | written | yes | yes |
| `dyn`: sizes and alignments read from a table | written | yes | yes |
| `dyn`: constants and parts read from a table (`ReadConstant`) | written | yes, but not through a forwarded constant or a constant parameter | yes |
| Page mapping on `memory.grow`, with a list of free blocks | written | yes | yes |
| `Abort` as the `rattle.abort` import, stack overflow as an abort | written | yes | yes |
| System calls as imports | written | `write`, `read`, `clock_gettime`, `nanosleep`, `getrandom` | `write`, `read`, `clock_gettime`, `nanosleep`, `exit_group` |
| Atomics: plain loads and stores in a program that never spawns, atomic instructions in one that does | written | yes | yes |
| Threads: `Spawn`, `Wait`, `Wake`, each thread an instance on one shared memory | written | yes | yes |
| SIMD (`Statement::Vector`), as scalar code over the lanes: `EachLane`, `AllOnesIf`, `Select`, `ToBitmask`, arrays | written | yes | yes |
| SIMD: `Fold` and the shuffles | written | yes | yes |
| SIMD: `LaneIndices`, `GetLane`, `SetLane`, `ToBools`, masked loads and stores | written | yes | no |
| SIMD: `Gather`, `Scatter`, `Reinterpret` | written | no | no |
| SIMD: the SHA-256 operations | trap | yes | no |
| Coroutines (`Entry::Resume` and `Label`), steered to the label through the blocks around it | written | yes | yes |
| Foreign functions (`IndirectC`, `CFunctionPointer`) | trap | no | no |

The JS host provides `write`, `read`, `readv`, `writev`, `preadv`, `pwritev`, `report`, `clock_gettime`,
`gettimeofday`, `nanosleep`, `clock_nanosleep`, `poll`, `ppoll`, `select`, `pselect6`, `getrandom`,
`exit_group`, `exit`, `ioctl_tiocgwinsz`, `ioctl_tcgets`, `ioctl_fionread`, `ioctl_fionbio`,
`fcntl_getfl`, `sched_yield`, `sched_getaffinity` (one processor for each thread it may start), `getpid`
and `gettid`; over a table of descriptors `close`, `dup`, `dup2`, `dup3`, `fcntl_dupfd`,
`fcntl_dupfd_cloexec`, `fcntl_getfd`, `fcntl_setfd`, `close_range_cloexec`, and pipes in its own memory
with `pipe`, `pipe2`, `tee` and `splice`; and over files in its own memory `open`, `openat`, `lseek`,
`pread64`, `pwrite64`, `ftruncate`, `fsync`, `fdatasync`, `fstat`, `newfstatat`, `statx`, `getdents64`,
`chdir`, `fchdir`, `getcwd`, `readlink`, `readlinkat`, `mkdir`, `mkdirat`, `unlink`, `unlinkat`, `rename`,
`renameat` and `renameat2`, with `/dev/null` as the one device. Any other
system call that a program imports returns `-ENOSYS` and is named once on standard error. Sockets,
signals, other processes and the files of the machine are not provided.

## Build and try

**The tests that need no Rattle compiler.** On a machine with a Rust toolchain, Node 20 or later and
[wasm-tools](https://github.com/bytecodealliance/wasm-tools):

```
cargo test
```

The hand-written modules need [wabt](https://github.com/WebAssembly/wabt):

```
wat2wasm tests/abi/hello.wat -o /tmp/hello.wasm
node host/node.mjs /tmp/hello.wasm
```

**Compiling a Rattle program.** On x86-64 Linux with AVX2, `curl`, `zstd` and Node 20 or later. The first
line installs the [released compiler](https://github.com/mikamika06/rattleup), an unofficial build of
upstream's commit `3237c1496`, into `~/.rattle`; the second unpacks
[release v0.1.0](https://github.com/mikamika06/rattle-wasm/releases/tag/v0.1.0) of this project, which has
the tool as Rattle compiled it, the library's MIR and the JS host:

```
curl -fsSL https://raw.githubusercontent.com/mikamika06/rattleup/main/install.sh | sh
curl -fsSL https://github.com/mikamika06/rattle-wasm/releases/download/v0.1.0/rattle-wasm-v0.1.0-x86_64-linux.tar.gz | tar -xz
rattle-wasm-v0.1.0-x86_64-linux/bin/rattle-wasm-build ~/.rattle/examples/hello.rt hello.wasm
node rattle-wasm-v0.1.0-x86_64-linux/host/node.mjs hello.wasm
```

`rattle-wasm-build` takes a program of one file. It runs `rattle mir` on it and then `rattle-wasm` on that
file's MIR and the library's. A program of several crates is compiled crate by crate:
[docs/BUILDING.md](docs/BUILDING.md) says how, and how the game is built.

**Building the tool.** Nine commands and two minutes with the released compiler, and no Rust toolchain:
[CONTRIBUTING.md](CONTRIBUTING.md), "Getting started in ten minutes". With an upstream tree in which
`bootstrap.sh` has finished, [docs/BUILDING.md](docs/BUILDING.md).

**In a browser.** The page runs a module in a worker and draws its terminal output on a canvas. It needs
cross-origin isolation, which the small server here provides:

```
node host/serve.mjs            # then open http://127.0.0.1:8377/web/?wasm=PATH&cols=80&rows=24
                               # more of the query: arg=WORD, env=NAME=VALUE, stdin=nowait, font=16
npm install && npx playwright install chromium
npm run test:browser
```

## Where things are

| Path | What it has |
|---|---|
| `src/` | The generator: MIR in, a WebAssembly module out. `src/wasm/` writes the binary format |
| `shim/` | Stand-ins for upstream's `base`, `limits`, `mir` and `layout` crates, for cargo only |
| `host/` | The JS host: the imports, a Node runner, a worker, a canvas terminal, a server that sets the isolation headers |
| `web/` | The page |
| `scripts/` | Building the tool with Rattle, writing a program's MIR, differential runs against the interpreter, `wasm-opt` |
| `tests/` | Tests that build MIR by hand; `tests/rattle/` has Rattle programs for differential runs; `tests/abi/` has hand-written modules for the host; `tests/browser/` drives the page |
| `docs/DESIGN.md` | The shape of the project, the ABI, the memory model, control flow, generics, system calls |
| `docs/TESTING.md` | The tests that exist, and the results of the differential runs against upstream's interpreter |
| `docs/census.tsv` | Each MIR construct lowered in a program that ran right: times lowered, number of programs |
| `docs/BUILDING.md` | Building the tool and compiling programs with it, with the times measured |
| `CONTRIBUTING.md` | How to change the code and what a change needs |

Open tasks are in the [issues](../../issues).

## License

Apache-2.0, as Rattle. See `LICENSE` and `NOTICE`.
