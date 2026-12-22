# Testing

## What exists

**Generator tests** (`tests/*.rs`, run by `cargo test`). Each builds a small program as MIR by hand with the
`mir` crate's buffers, compiles it with the generator built against the stand-ins in `shim/`, checks the
module with `wasm-tools validate`, runs it with `node host/node.mjs` and compares the exit status and the
output. The modules are kept in `target/cases/` for inspection with `wasm-tools print`.

These tests check the generator against what the test's author expects the MIR to mean. They do not check
the stand-ins against upstream, and they do not check upstream's lowering of source to MIR.

**Stand-in tests** (`shim/layout/tests`). They check the stand-in layout engine against layouts written
down by hand.

**Host tests** (`tests/abi/*.wat`). Hand-written modules that import what the ABI names. They are run with
`wat2wasm --enable-threads` and `node host/node.mjs`. `threads.wat` starts eight threads in two rounds on a
shared memory and waits for them.

**Page tests** (`tests/browser/page.test.mjs`, run by `npm run test:browser`). Playwright opens the page in
headless Chromium with the hand-written modules and checks the text on the terminal, the colour of a cell
and of a pixel of the canvas, a `poll` that times out, keys, and the exit status.

**Rattle programs** (`tests/rattle/NAME/main.rs`). Small programs in Rattle's Rust dialect, each about one
part of the support matrix. They are compiled by Rattle and compared with upstream's interpreter by
`scripts/differential.sh`, below. They need the released compiler and upstream's sources
([CONTRIBUTING.md](../CONTRIBUTING.md), "Getting started in ten minutes").

**The game in the page** (`tests/browser/game.test.mjs`). Skipped unless `target/web/lanternwold.wasm`
exists; [BUILDING.md](BUILDING.md) says how to make it. One test runs the game in the terminal page. The
other opens the play page, digs a block and changes the size of the window, and checks that the save the
page then stores has the dig in it. That one found that the page took the empty file of a save just
opened for a whole save, and so lost every change at each change of size.

## Differential tests against the interpreter

Upstream's interpreter (`rattle interpret`) reads the same MIR files as this tool and is the definition of
what a program does. `scripts/differential.sh WORK PROGRAM_DIR...` does this for each program:

1. Finds the programs of the folder: a root file in the folder itself or in its `src/`, and every
   `src/main.rt` or `src/main.rs` further down. A program in a subfolder is named with dots,
   `allowing.fallible` for `allowing/fallible/src/main.rt`. A folder with neither holds one program in
   each file that a `program_test` of its `BUILD.bazel` names, `slots.moves` for `slots/moves.rt`.
2. Writes MIR for the library crates once, and with `rattle mir` for the program and for each crate that
   its `BUILD.bazel` lists as a dependency, in order.
3. Runs `rattle interpret` on those files, keeping standard output and the outcome.
4. Runs `rattle-wasm` on the same files, then `node host/node.mjs` with an empty standard input.
5. Compares standard output byte for byte, and the status: the value that `main` returns, or 132 for an
   abort.
6. If the interpreter gives no outcome (it has no files and makes no raw system calls), or the
   `program_test` in `BUILD.bazel` says `interpret = False`, runs the module as that test says, with its
   `input` and its `arguments`, or else with the name of a folder in the host's memory where upstream
   gives a scratch folder, and compares with the `status` and `output` declared there. A test that asks
   for environment variables, a signal, a limit, a network or code in C is not run that way; such a
   program is compared with the interpreter if that gave an outcome.

It prints one line for each program: `same`, `as declared`, `differs`, `trapped: REASON` (the program ran
into a statement that was compiled to a trap), `did not compile: REASON`, `no MIR: REASON` or
`no root file`. It also merges the census of the programs that came out the same into `WORK/census.tsv`.

```
export TREE=... STAGE=... RATTLE=... TOOL=out/rattle-wasm       # as in BUILDING.md
scripts/differential.sh work/first $TREE/tests/first_programs/*/
scripts/differential.sh work/programs $TREE/tests/programs/*/
scripts/differential.sh work/own tests/rattle/*/
```

Results on 19 December 2026, at the commit that gave the threads of a program one table of descriptors;
the first three runs take 105 seconds and the others 20 minutes, 13 of them for `tests/library`:

| Programs | Same | Not the same |
|---|---|---|
| upstream's `tests/first_programs` | 26 of 26, six of them ending in a panic; each also equals its `expected.txt` | none |
| `tests/rattle` | 13 of 13, one ending in a panic and one in a stack overflow | none |
| upstream's `tests/programs`, 122 programs in 57 folders (`by_hand` holds only libraries) | 103 same as the interpreter, 9 as declared in `BUILD.bazel` | 10, listed below |
| upstream's other test folders, 606 programs | 514 same as the interpreter, 53 as declared in `BUILD.bazel` | 39, listed below |

The 105: `allocator.app`, `allocator.dyn_app`, `allowing`, `allowing.fallible`, `allowing.frugal`, `allowing.growing`, `allowing.jumping`, `allowing.listed`, `allowing.logs`, `allowing.machine_code`, `allowing.marked`, `allowing.reading`, `allowing.system`, `asm_identity`, `assembly`, `assembly.avx512`, `assembly.avx512_copies`, `assembly.avx512_instructions`, `assembly.floats`, `assembly.fma`, `assembly.instructions`, `assembly.structs`, `bare`, `blocks`, `boxes`, `cancel`, `cat`, `cells`, `chosen`, `counter`, `cp.named`, `dekker`, `destructors.branch`, `destructors.cache`, `destructors.chain`, `destructors.counted`, `destructors.detached`, `destructors.diamond.top`, `destructors.initial`, `destructors.late`, `destructors.layers.app`, `destructors.layouts`, `destructors.merging`, `destructors.nested`, `destructors.uses.buffer`, `ended`, `endless`, `families.app`, `feeding.app`, `forks`, `head`, `hello`, `impl_trait.game`, `impl_trait.plumber`, `importing`, `inputs.echo`, `inputs.variable`, `keyed.app`, `keyed.bank`, `keyed.counting`, `keyed.in_order`, `keyed.oneshot`, `later.app`, `lending.reader`, `levels.app`, `levels.assembly`, `levels.claim`, `levels.instances`, `levels.linked`, `levels.printing`, `levels.specs`, `linear`, `linear.emptied`, `local`, `macros`, `migrating`, `mutex`, `noting`, `operations`, `orders.app`, `orders.rivals`, `owner.app`, `quadratic`, `quadratic.solve`, `queue.app`, `reports`, `reports.never`, `separate.c`, `set.app`, `shapes.app`, `showing`, `steps`, `steps.gauges`, `steps.natives`, `steps.payloads`, `steps.twins`, `text`, `tied`, `triples`, `triples.closure_specs`, `triples.marks.conditions`, `triples.marks`, `triples.reports`, `vec.app`, `writers`.

The 9 that upstream does not interpret and that give the status and output of their `program_test`:
`allowing.library`, `cat.vectored`, `cp`, `cp.named`, `inputs.echo`, `linux.exists`, `linux.others`,
`linux.unclaimed`, `orders.scalars`. The two after `linux.exists` make raw system calls on descriptors and
pipes; the host answers `-ENOSYS` to nine of their calls, which those programs accept.

The 10 others of `tests/programs`:

| Outcome | Programs | Why |
|---|---|---|
| trapped | `assuming` | It calls a function written in C |
| not run | `linux.options`, `linux.signals`, `linux.sockets`, `linux.tcp` | Their tests need a network or a signal |
| no test upstream | `reopen`, `replace`, `replace.durable`, `save` | They write files in their working directory, so upstream runs none of them. `scripts/files.sh` below checks the last three. `reopen` returns 0 |
| no test upstream | `printers` | Two threads print with no lock, in any order. The status is the interpreter's, the order of the four letters is not |

**The other folders.** Each folder of upstream's `tests` other than the two above was given to the
script, folder by folder (`scripts/differential.sh work/library $TREE/tests/library/*/`). Seventeen hold
programs:

| Folder | Programs | Same | As declared | Others |
|---|---|---|---|---|
| `library` | 245 | 196 | 44 | 5 |
| `dialect` | 161 | 159 | 2 | 0 |
| `language` | 113 | 111 | 1 | 1 |
| `ffi` | 26 | 1 | 1 | 24 |
| `prover` | 25 | 23 | 0 | 2 |
| `arrays` | 15 | 13 | 0 | 2 |
| `files` | 6 | 1 | 3 | 2 |
| `buffer_lists` | 3 | 0 | 1 | 2 |
| `random`, `runner`, `unproved` | 2 each | 4 | 1 | 1 |
| `alignment`, `deep`, `generate`, `outside`, `panic`, `rules` | 1 each | 6 | 0 | 0 |

The 39 others:

| Outcome | Programs | Why |
|---|---|---|
| trapped | 22 of `ffi` | They call functions written in C |
| trapped | `arrays/large`, `ffi/large`, `ffi/large_values` | A value in them is larger than the 4 GiB that a module's memory can hold |
| differs | `arrays/patterns` | It allocates 5 GiB, which ends in a heap overflow here |
| differs | `buffer_lists/offsets` | It reads and writes its standard input and output at offsets, so they have to be files |
| not run | `buffer_lists/messages`, `library/net.empty`, `library/net.options`, `library/net.sockets`, `library/net.threads`, `library/sequences.large_fills` | Their tests need a network, a signal or a limit |
| no MIR | `language/macros.variables`, `prover/libraries.order`, `prover/vectors`, `random/sample` | They need build variables or build steps that the script does not do |
| no test upstream | `files/directories`, `files/same_file` | Upstream builds them and runs neither |

These folders found six faults, each fixed with a test: a multiply-add that rounded twice
(`dialect/numbers`); a `match` on a 128-bit value, refused (`language/patterns.keys`); a `transmute`
between a signed and an unsigned integer of 8 or 16 bits that kept the old extension
(`library/values.transmutes`); a stack of 1 MiB where upstream's tests run with 8 MiB, and deep recursion
that ran out of the engine's stack before the program's own (`arrays/filled`, `dialect/shared_recursion`
and five more); signed 128-bit division, 128-bit byte swap and bit reversal of every width, refused
(eight programs of `library`); and in the host, a `dup2` onto descriptor 2 that a panic's message ignored, a file's mode,
`getdents64`, a working directory, `/dev/null`, an empty path, an offset below zero, a spawn while
64 threads run, and files and pipes that each thread had for itself (`library/io.pipes`,
`library/io.threads`, `library/io.failed_writes`). One program made the tool run without end: `ffi/signals` has a function that calls
itself at two growing types ([DESIGN.md](DESIGN.md), section 6).

**Threads.** At the commit that added threads, 26 of the 105 programs of `tests/programs` that then
agreed started threads, and so does `tests/rattle/threads` (spawned and scoped threads,
a mutex, atomics of four widths with every update, thread-locals, a thread with a 4 MiB stack). Each of
those 27 was run 60 more times, 14 at once, on a machine with 128 processors: 1,620 runs, all with the
interpreter's output and status. Before the hosts started with a large memory, 19 of 10,000 runs of
`tests/rattle/threads` trapped in an atomic load ([DESIGN.md](DESIGN.md), "Threads", says why); after,
none of 6,000. At the commit of these results, the 47 programs with threads that agree
in `tests/programs`, `tests/rattle` and `tests/library` were each run 30 more times, 14 at once: 1,410
runs, all with the interpreter's output and status. The three programs of `tests/library/io` whose
threads share a pipe or a file were each run 30 times as well: 90 runs, all as declared.

`scripts/files.sh WORK`, run after the script above has built the programs in `WORK`, gives the file
programs files in the host's memory and checks what they leave (`node host/node.mjs --file NAME=PATH` puts
a file there, `--files LIST` writes the name, size and SHA-256 of each file at the end). Seven checks pass:
`cp` and `cp.named` copy a file of 3,000 lines over one of 4,000, as upstream's `copies.sh` does; `cp` fails
with status 1 when `in` is missing; `save` writes its input to `out`; `replace` leaves `out` with one byte
and no `new`; `replace.durable` leaves `out` with 4,096 zeros; `cat.vectored` copies 4,000 lines through
`readv` and `writev`.

One bug of the generator was found by a program and fixed with a test: `tests/rattle/integers` showed that
a saturating product of signed 64-bit integers was refused. Upstream's programs found none. Before any
program was compiled, two reviews of the lowering against the interpreter's source had found four wrong
values (saturating signed division and absolute value of the least integer, bit counts of 128-bit integers,
the alignment of frames that hold 32- or 64-byte vectors).

What these runs do not cover:

- The executable that upstream's own backend makes is not compared. A difference between it and the
  interpreter would be upstream's business.
- No program here reads arguments, the environment, the clock or random bytes, since the interpreter's
  answers to those cannot be compared. The game reads all but random bytes.
- [census.tsv](census.tsv) lists what was lowered in the 657 programs that came out the same (656 here and the game):
  construct, times lowered, number of programs. A construct that is not in it has been run only by the
  host tests, with the generator built by cargo.

## The game as a test

`lanternwold --hashes --script reel --size 64x36 --samples 1 --threads 1` renders 449 frames of a fixed
flight and prints a hash of each and of all. The game's repository pins the last line,
`frames 449 combined 7d14545183a052c7`, for its builds by rustc on two platforms, and the module made here
prints the same line under Node, with `--threads 1` and with `--threads 4`. That run does floating-point
rendering, hashing, formatting and allocation, and no file or clock takes part in it.

## Optimized modules and speed

The generator does little optimization: small structs live in locals, a copy of at most 32 bytes is loads
and stores, a value built from constants alone is in the image, every other aggregate goes through the
frame in linear memory, nothing is inlined, and each generic function is copied as written.
`scripts/optimize.sh IN.wasm OUT.wasm [LEVEL] [WASM_OPT_OPTION]...`
runs Binaryen's `wasm-opt` (default `-O2`) with the features the modules use (bulk memory, threads,
saturating float-to-integer, sign extension, multi-value). The page's module is made with
`-O3 --always-inline-max-function-size=60` (`scripts/pins.sh`).

What was run, with `wasm-opt` version 134 and those options:

- The 333 modules that `cargo test` leaves in `target/cases/`: each exits with the same status and prints
  the same as the original, and together they shrink from 537 KB to 135 KB.
- The 266 modules of the three runs above, of `tests/arrays` and of `tests/language` that agree with the
  interpreter: the same holds, and they shrink from 21.7 MB to 12.4 MB.
- The game: 676 KB becomes 384 KB (150 KB after gzip), and both print the pinned
  `frames 449 combined 7d14545183a052c7`.

### The game's frame time

The game's own benchmark, `--bench N --script reel --size WxH --threads T --samples 1`, mean time to render
a frame in milliseconds, best of three runs, for 1, 2, 4 and 8 threads. "Before" is the module the page
had until 19 December in the afternoon (game `69f882f`, `wasm-opt -O3`), "now" is the module of
`scripts/site.sh` (game `2547ba5`). Both print the same hashes.

On a rented machine (Intel Core Ultra 9 285K, 24 cores, Node 22.12):

| Build | 160x90: 1 | 2 | 4 | 8 | 640x360: 1 | 2 | 4 | 8 |
|---|---|---|---|---|---|---|---|---|
| module before | 4.69 | 3.43 | 2.45 | 1.72 | 72.0 | 38.3 | 20.8 | 15.2 |
| module now | 3.24 | 2.46 | 1.58 | 1.05 | 48.8 | 26.4 | 14.5 | 9.1 |
| module now, as emitted | 6.89 | | | | | | | |
| upstream's x86-64 backend, `-O3 --whole-program`, game `69f882f` | 2.23 | 1.66 | 0.85 | 0.48 | 34.2 | 23.4 | 12.2 | 6.6 |
| the same, game `2547ba5` | 2.10 | 1.52 | 0.82 | 0.49 | 30.7 | 21.6 | 11.2 | 6.0 |
| rustc 1.100 release, game `2547ba5` | 1.87 | 1.43 | 0.76 | 0.49 | 28.5 | 20.0 | 10.3 | 5.6 |

The x86-64 executable of upstream's backend is the one that the game's `scripts/prove.sh` builds from the
released toolchain. On one thread the module is now 1.5 to 1.6 times slower than it. The same game built
by rustc for `wasm32-wasip1` and run in the same Node takes 2.73 ms at 160x90 on one thread, so about a
sixth of the module's time is still the generator's; the rest of the distance to native code is the
engine's.

In Chrome 159 on an Apple M4 Max laptop with other work running (`tests/browser/bench.mjs`):

| Module | 320x180: 1 | 2 | 4 | 8 | 640x360: 1 | 2 | 4 | 8 |
|---|---|---|---|---|---|---|---|---|
| before | 28.4 | 15.1 | 8.8 | 6.3 | 123.2 | 61.0 | 33.5 | 21.5 |
| now | 15.2 | 8.1 | 4.9 | 3.7 | 59.0 | 32.3 | 18.0 | 11.5 |

What made the difference, measured one step at a time at 320x180 on one thread:

- Wider inlining in `wasm-opt` (`--always-inline-max-function-size=60`). In Chrome it took 29 percent off
  the old module's frame, in Node on x86-64 15 percent. A limit of 30 gives less, and 90, 120 and 250 give
  nothing more; `-O4`, `--partial-inlining-ifs` and keeping the panic functions out of line changed nothing.
- Copies of at most 32 bytes as loads and stores in the generator: 3 percent in Node.
- Three changes in the game, each with the same pixels: a ray that climbs above every block of the chunks
  around it stops there (a quarter of the chunk jumps of a frame with half sky), the jump from chunk to
  chunk does less arithmetic, and the light at a corner reads its eight neighbours from one chunk when
  they are in one. Together 6 to 15 percent in Node, depending on the view; rustc's native build gained 10
  to 17 percent from them.
- All of it together: 30 percent in Node on x86-64 on three still views (17.7, 17.2 and 14.0 ms became
  12.4, 11.3 and 10.0), and about half in Chrome on the laptop.
- The render threads take bands of rows from one list, where each had a fixed share of the picture and
  the frame waited for the slowest core. On the laptop under Node, eight threads went from 7.2 and 7.6 ms
  in two runs to 6.0 and 6.4 at 320x180; on the rented machine nothing changed.
- The game writes a raw frame in place. A played frame at 640x360 on eight threads, with the write of the
  frame, went from 12.7 ms to 10.3 on the rented machine.

A profile of the old module at 320x180 on one thread, for a view with half sky, by turning parts off:
shadows 19 percent of the frame, the light at corners 12, clouds 4, reflections 3, the HUD 1; with those
four effects off, 67 percent remained for the first ray of each pixel, its shading and the sky. By function,
`march` (the walk of a ray through the blocks) had 45 percent on the laptop and 29 on x86-64. The hand-off
between threads costs 0.1 to 0.2 ms a frame, and the page spends about 0.5 ms a frame on putting a 384x216
picture on the canvas.

### What the page settles on

The page picks the largest picture that it expects to draw in 28.7 ms and steps down when a frame takes
over 36.7 ms. `tests/browser/settle.mjs URL QUERY[@RATE]...` opens it, waits and prints the rate and the
size. `@4` gives the page's process a quarter of the processor's time, workers too, by stopping and
continuing it (`tests/browser/duty.mjs`, a quarter of a millisecond on at a time); `@page4` is Chrome's own
`Emulation.setCPUThrottlingRate`, which slows only the page's thread: Chrome answers the same command for
a worker with "Operation is only supported for pages, not workers", and the game renders in workers.

Chrome 159 on the laptop, a 1280x720 window, old module and new module in turn:

At a fixed size (`tier=N` in the address), frames a second; the page shows at most 60:

| Size, threads, processor | Old module | New module |
|---|---|---|
| 640x360, 8 threads, all of it | 31.5 | 59.9 |
| 384x216, 2 threads, all of it | 42.7 | 59.9 |
| 278x156, 2 threads, a quarter | 20.6 | 37.2 |
| 278x156, 2 threads, a sixth | 13.6 | 28.1 |
| 278x156, 4 threads, a quarter | 36.0 | 57.6 |
| 278x156, 4 threads, a sixth | 24.2 | 49.1 |
| 384x216, 4 threads, a quarter | 18.8 | 38.9 |
| 384x216, 4 threads, a sixth | 13.2 | 26.6 |

What the page settled on by itself after a minute, two runs each (`@page` rows: one run of 40 s):

| Run | Old module | New module |
|---|---|---|
| `-` (8 threads) | 38 and 38 fps at 640x360 | 47 and 49 fps at 906x510 |
| `threads=2` | 35 and 39 fps at 452x254 | 41 and 33 fps at 640x360 |
| `threads=2@4` | 42 fps at 192x108, 33 at 230x130 | 35 and 34 fps at 320x180 |
| `threads=2@6` | 37 fps at 160x90, 35 at 192x108 and 160x90 | 43 and 39 fps at 230x130 |
| `threads=4@4` | 36 and 37 fps at 278x156 | 47 and 44 fps at 384x216 |
| `threads=4@6` | 45 and 42 fps at 192x108 | 44 and 46 fps at 320x180 |
| `threads=2@page4` | 35 fps at 384x216 | 40 fps at 534x300 |
| `threads=2@page6` | 41 fps at 384x216 | 46 fps at 534x300 |
| `threads=4@page4` | 39 fps at 452x254 | 41 fps at 640x360 |
| `threads=4@page6` | 32 fps at 534x300 | 44 fps at 640x360 |

So with a quarter or a sixth of the processor the page now shows about twice as many pixels (1.9 to 2.8
times) at a rate that is the same or higher, and at a fixed size about twice the frames.

The laptop had other work running, and that shows in two more runs of `-`, taken while its load average
was over 27: the old module reached 640x360 at 46 and 44 fps, and the new one stayed at 192x108 at 51 fps
for the whole minute. With eight threads under that load a frame follows the last after 19 ms at any small
size (at a fixed 192x108 the old module gives 52 fps there and the new one 52), and the page expects the
next size to take 1.44 times as long, which is at its limit of 28.7 ms. The page's rule was not changed
here.

### Earlier figures

Before 19 December in the afternoon, on another machine (AMD EPYC 7B13, Node 22.12, other work running on
it), `--bench 120 --script reel --size 160x90 --threads 1 --samples 1`:

| Build | Mean per frame |
|---|---|
| this tool before 19 December, as emitted | 51 to 60 ms over three runs |
| this tool before 19 December, then `wasm-opt -O3` | 46 ms |
| this tool with small aggregates in locals, as emitted | 23 to 25 ms over four runs |
| the same, then `wasm-opt -O3` | 12 to 15 ms over seven runs |
| the same with `--threads 2` | 8.0 ms |
| the same with `--threads 4` | 4.5 to 4.7 ms |
| the same with `--threads 8` | 2.6 ms |
| upstream's x86-64 backend, `--baseline` objects from stage 1 of the bootstrap | 120 ms |
| upstream's x86-64 backend, dev build | 6.8 and 8.2 ms in two runs |
| upstream's x86-64 backend, `-O3` | 4.8 ms |

Those three x86-64 executables were built by the game's author with upstream's compilers, not here, and the
baseline one was not measured again. The first change of 19 December keeps small aggregates in wasm locals,
passes them as several values, stops copying a parameter that the callee does not assign, and keeps the pair
of a checked operation in locals ([DESIGN.md](DESIGN.md), section 3 and "Calls"). A profile before it
showed over half of the frame time in small library functions (`Vec::deref`, `slice::from_raw_parts_mut`,
`check_bound`, the operators of a vector of three floats) that moved 12-byte and 16-byte values through the
stack in memory. The game's ray caster has no vector statements in MIR, so `v128` would change nothing
there.
