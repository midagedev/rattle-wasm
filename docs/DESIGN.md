# Design

This page says what rattle-wasm is, why it has the shape it has, and how it turns MIR into a WebAssembly
module. It describes the code in `src/`. Where the code does not yet do what a section says, the section
says so. What has been run, and with what result, is in `docs/TESTING.md` and `docs/BUILDING.md`.

## 1. The shape: a separate tool that reads MIR files

Upstream's driver has no target switch: `BuildTarget` has one member, `X64Linux`, and the steps after MIR
(`bodies`, `export`, `object`, `link`) are specific to x86-64 and to upstream's table runtime. Two shapes
were possible.

- (a) A fork of upstream with `compiler/backend/codegen/wasm/` and a switch in the CLI.
- (b) A tool in its own repository, written in Rattle against upstream's `mir` and `layout` crates, that
  reads the files `rattle mir` writes and emits a `.wasm`.

This project is (b), for three reasons.

1. **The delta to upstream is zero lines.** Upstream does not take contributions, so a fork would carry its
   patch across every upstream change, in a tree of proofs that the patch must not disturb. The tool depends
   only on the format of `.rtm` files and on the public API of six crates (`mir`, `layout`, `base`, `limits`,
   `encoding`, `file_header`).
2. **Outsiders can build it without the bootstrap.** A fork is built by bootstrapping the whole compiler,
   which takes hours. The tool is a small crate: with any built `rattle` it compiles in one `interface`,
   `object` and `link` step against the stage's object files, in under half a second. Its dependency
   closure is 16 crates and has no AnTT code, so linking needs no proof image. Without any `rattle` at all, the same source builds with cargo against the stand-ins in `shim/`,
   which is how the tests run.
3. **There is an oracle for free.** `rattle interpret` reads the same `.rtm` files. Any program can be run
   by both and compared (`docs/TESTING.md`).

What (b) costs: the tool must be built against the same source tree as the `rattle` that wrote the files,
because the file header carries a hash of the sources, and it cannot reuse upstream's `bodies` step, so it
makes its own copies of generic functions (section 6).

The tool takes `.rtm` files because they are what the interpreter takes. Each holds a header line, the
versions of the crates it was built against, the compiler's limits, and then a unit (a list of functions and
a list of declarations, each with its id and name) and the names of foreign functions. `src/main.rs` reads
up to the end of the unit with upstream's `encoding` and `file_header` crates. Upstream reads the same file
through its `cli` and `codegen` crates, which the tool does not use because they pull in most of the
compiler.

## 2. The pipeline

```
rattle mir  (each crate)          ->  NAME.rtm
rattle-wasm NAME.rtm ... -o out.wasm   reads every unit, finds main, compiles what main reaches
node host/node.mjs out.wasm            or the page in a browser
```

Inside the tool:

1. `program.rs` collects every function, type, impl, static and thread-local of all units.
2. `driver.rs` runs passes. A pass starts from `main`, compiles every function instance that is reached,
   lays out the statics that are reached, and writes the module. A pass may learn of a witness, a table key
   or a system call that it did not know when it started. Then the pass is run again with what it learned,
   until one learns nothing (section 6).
3. `src/wasm/` writes the binary: types, imports, functions, a table, a memory, globals, exports, elements,
   code, data and a `name` section.

`main` is `ItemId::root(crate).child("main")` with no parameters and a `u8` result, as in the interpreter.
The module exports `_start`, which calls it and returns the status, and `memory`. It also exports
`rattle_map`, the page-mapping helper, and, if the program reads its arguments or environment, the global
`rattle_inputs`, the address of the loader's `inputs` static.

## 3. Values

Upstream's layouts are those of x86-64: `usize` and pointers have 8 bytes. rattle-wasm keeps them. A MIR
pointer is an `i64`, and each access wraps it to an `i32` address. The reason is that MIR, and so the
program the proofs are about, is fixed before the backend runs: sizes, field offsets and constants are
already in the MIR and in the statics. A 32-bit `usize` would be a different program. The cost is one
`i32.wrap_i64` an access and pointers that are twice as wide as they need to be. Memory64 would remove the
wrap (issue list).

Every type has a class:

| Class | Types | Held in |
|---|---|---|
| `Zero` | Anything of size 0 | Nothing |
| `I32` | `bool`, integers up to 32 bits | A wasm local |
| `I64` | 64-bit integers, pointers | A wasm local |
| `F32`, `F64` | Floats | A wasm local |
| `Memory` | Structs, enums, arrays, `MaybeUninit`, 128-bit integers, vectors | A slot in the function's frame, or several wasm locals (below) |

**Small aggregates in locals.** A type of class `Memory` is kept in wasm locals, one for each scalar in
it, when it is a struct with one variant and no tag, at most 64 bytes, whose fields are scalars or such
structs, with at most eight scalars in all (`parts.rs`). A slice reference, a vector of three floats, a
`Vec` and the pair that checked arithmetic returns are of this kind; enums, arrays, 128-bit integers and
vectors are not. `MaybeUninit` of such a struct counts only when the scalars cover every byte, so that a
copy still moves every byte. `Construct`, `Extract`, moves, `Load`, `Store`, calls and returns work on the
locals. Every other reader takes the value's address: the locals are first written to the value's frame
slot. Every other writer writes the frame slot, and the locals are loaded from it after the statement.

**Copies.** A value kept in the frame is copied with loads and stores when it is at most 32 bytes: pieces
of 8, 4, 2 and 1 bytes, every load before the first store, so the two may overlap. A longer one is a
`memory.copy`. The game's renderer copies 12-byte and 16-byte values many times for each pixel, and in
Node 22 its frame took about 3 percent less time with the loads and stores ([TESTING.md](TESTING.md)).

A small integer in a local is kept canonical: zero-extended if unsigned, sign-extended if signed. Each
operator that can leave other bits set restores this.

A 128-bit integer is two `i64` halves in memory, low first. Small operations are inline; multiply, shifts
and unsigned divide call helpers that the module carries (`runtime.rs`).

## 4. Memory

```
0x0000_0000  one unused page, so that a null pointer is never a valid address of a value
0x0001_0000  the stack, 8 MiB by default (--stack-size), growing down from its top
0x0081_0000  the image: table records, dispatch rows, statics, thread-locals, messages
     ...     rounded up to a page: the heap, grown with memory.grow
```

The image is written as data segments that leave out its runs of 24 or more zero bytes.

**The stack.** MIR locals are not addressable, so scalars live in wasm locals. Values of class `Memory`
and the storage of `WithStorage` live in the function's frame on a stack in linear memory. Global 0 is the
stack pointer. A function that uses its frame starts by lowering the stack pointer by the frame size, which
is known only after the body is compiled, so the prologue is put in front afterwards. It aborts with
`StackOverflow` if the new pointer leaves the stack. A function that never uses its frame has no prologue.
The main thread's stack is 8 MiB, the limit that Linux gives a process by default and that upstream's
tests run under, and a thread's is 2 MiB unless the program asks for a size. Calls also use the engine's
own stack, which the module cannot check: when that one runs out first, the hosts report the engine's
error as a stack overflow too. The Node runner therefore runs the program in a worker with an engine
stack of 64 MiB (16 MiB for each further thread), so that the program's own stack is the one that runs
out. A page has whatever the browser gives a worker, about 1 MiB in Chrome, which is less than deep
recursion needs.
Storage of a `WithStorage` is released when its body ends, so sibling scopes share room.

**Calls.** A scalar argument is a wasm argument. An aggregate kept in locals is passed as its scalars,
in order of offset, and returned as several results. Any other argument of class `Memory` is passed as
the `i32` address of the caller's copy. The callee copies it into its own frame on entry only if its body
assigns to that parameter or has vector statements; otherwise it reads the caller's copy, which nothing
else can reach while the callee runs. Any other result of class `Memory` is written through a hidden
first parameter, the address of the caller's target local, and only by the return itself. Arguments
of class `Zero` are left out. Returns branch to the end of the function, where the stack pointer is
restored.

**Function pointers** are indices into the module's one table, as an `i64`. Index 0 is never filled, so a
null function pointer traps when called.

**Statics** are laid out in the image at compile time with their initial values, which MIR gives as
constants. A constant that names a function, a table or another static is resolved to its index or
address then. Thread-locals are zeroed blocks in the image in a program with one thread.

**Arguments and environment.** Upstream's `std::env` reads the loader's `inputs` static: six pointers that
bound the argument strings, the environment strings, `argv` and `envp`. The image holds one that describes
an empty argument list and an empty environment. Before `_start`, the host asks `rattle_map` for a block,
writes the strings and the two pointer arrays there in the layout of `library/std/src/env.rt`, and stores
the six pointers at `rattle_inputs`. The Node runner passes its own arguments and environment, and the page
takes them from its query (`name`, `arg`, `env`).

**The heap.** Upstream's allocator asks for pages with `MapPages`, `UnmapPages` and `RemapPages`. These call
helpers in the module. `map_pages` returns zeroed memory aligned to 2 MiB, which is what upstream's heap
wants for its segments. It takes the first free block with room for that and clears what it returns. If
there is none, it takes memory from the end, growing it as needed, and returns null if it cannot grow.

The free blocks are a list in order of address. Each holds the address of the next one and its own end in
its first eight bytes, and the word that holds the address of the first is in the image. Sizes are rounded
up to 4 KiB, upstream's page, since MIR may unmap any run of pages of a mapping and the rest has to stay as
it is. What `map_pages` leaves over goes on the list: the part of a free block before the aligned
address, the part after the end, and the gap that alignment leaves at the end of memory. `unmap_pages`
joins a block with the free ones that touch it. If the result is the last block, it leaves the list, and
the end of mapped memory moves back to its start. The next mapping at the end starts at the first 2 MiB
boundary from there, which is that address itself only if it is on one. The module's memory itself never
shrinks, since WebAssembly has no instruction for that. `remap_pages` maps a new block, copies, and unmaps
the old one.

`unmap_pages` clears nothing. A second word in the image holds the highest end that a mapping ever had, and
nothing above it has been written, so a mapping at the end clears only what lies below it. Clearing the last
block when it is given back would also write the gaps that alignment leaves in it, up to 2 MiB for each
small mapping, and the engine would then hold memory for pages that no program has touched. A free block has
no such mark, so one that is taken again is cleared over the whole size asked for, touched or not.

**Threads.** A program whose compiled code reaches `Spawn` gets a second shape of module, and the
generator decides which by compiling again once it has met one. A program that never spawns is compiled
as before, with its own memory, and nothing in this paragraph applies to it.

- The memory is imported as `env.memory`, shared, with a least size of one page and a greatest of 4 GiB.
  The data segments are passive, and the export `rattle_init` grows the memory to the image's size and
  copies them in. The host calls it once, in the main thread, before it writes the arguments.
- Every thread is an instance of the same module on that memory, in a worker of its own, so each has its
  own globals: the stack pointer, the lowest address of its stack (the stack check compares with this
  global where the other shape compares with a constant), and the address of its thread-locals. A
  thread-local is an offset from that global. The main thread's block is in the image.
- `Spawn(entry, argument, stack_size)` calls `rt.spawn`, which takes a region for the new thread, the
  thread-locals at its start and the stack above them, and hands the import `rattle.spawn` the entry, the
  argument, the region and its size. The host starts a worker, or wakes an idle one, which calls the
  export `rattle_thread` with those four values. That sets the three globals and calls the entry through
  the table. When the entry returns, the thread-locals are cleared and the region goes back. Regions of
  the usual size (a stack of 2 MiB) are kept in a list of 32 for the next spawn,
  since a program may start threads for every frame it draws. Others are unmapped.
- Atomic loads, stores, swaps, compare-exchanges and updates are the atomic instructions of the threads
  proposal. `Min`, `Max` and `Nand` have no instruction and are a loop around a compare-exchange. `Wait`
  is `memory.atomic.wait32` and `Wake` is `memory.atomic.notify`.
- The page helpers take a lock, since the free blocks and the end of mapped memory are shared by all
  threads. The lock, that end, the start of the list and the highest end are four words in the image. Under
  the lock they first grow the memory by 0 pages, so that the thread sees what others have added (below).
- An abort, a trap or `exit_group` in any thread ends the program, and so does the return of `main`,
  whatever the other threads are doing.

In the host (`host/threads.mjs`) a thread that has returned waits in its worker for the next spawn, on a
slot of a shared table, and a spawn that finds an idle slot wakes it without leaving the calling thread.
Only when none is idle does the request go as a message to the thread that owns the workers: the page,
or under Node the main thread, which is why the Node runner puts every program in a worker and keeps
its own thread for this. At most 64 threads run at once. A further `Spawn` waits until one of them
ends, and answers `false` if none does within ten seconds.

That owning thread also keeps the one table of descriptors of a program with threads, with its files and
pipes (`keeper` in `host/threads.mjs`), so that a file or a pipe that one thread opens is the same in every
other. A system call that names a descriptor or a path goes from a thread to the keeper as a message with
the call's name and its arguments, and the thread waits on a shared cell for the result. The keeper runs
the same code as the host of a program without threads, on the shared memory itself, so no bytes travel
in the message. Three kinds of call stay in the calling thread: the clock, sleeping, random bytes and the
like, which name no descriptor; a call on descriptor 0, 1 or 2 while that descriptor is still the terminal
(three shared flags, which the keeper sets when a `close` or a `dup2` replaces one); and a `poll` or
`select` over those alone. So a program that only draws and reads keys never leaves its thread. A read of
an empty pipe, or a `poll` with nothing ready and time left, is not answered at once: the keeper tries it
again after every later call and every 2 ms, until it has an answer or the time is over.

Two limits come from the engine and the host, not from the generator. A thread's own tables of open
files are not shared: each worker has its own in-memory files. And V8 lets a thread see that another
thread grew the memory only at its next interrupt check, while an atomic instruction checks its address
against the size the thread last saw. So an atomic access to a page that another thread has just added
can trap: 19 of 10,000 runs of the test program here did when the memory started at one page. The hosts
therefore start with a large memory, 1 GiB under Node and 256 MiB in a page (reserved, not used), and the
helper grows by at least 64 MiB at a time, so that a program meets this only if it outgrows the first
size while several threads run.

A free block may be in pages that another thread added, and both helpers read and write it, and `map_pages`
clears it. In a test of Node 24 on aarch64, where one thread added a page and another used it at once, 41 of
32,000 `memory.fill` instructions trapped after a `memory.size`, 50 with nothing before them, and none after
a `memory.grow` of 0 pages. That is why the helpers begin with one. It covers the thread that maps or
unmaps, not another that is handed the address.

## 5. Control flow

MIR is structured: `Block`, `Loop`, `Cond`, `Switch` and `Exit(depth)`. No control-flow graph is rebuilt.

| MIR | WebAssembly |
|---|---|
| `Block(body)` | `block ... end` |
| `Loop(body)` | `loop ... br 0 end`; falling off the end of the body repeats it |
| `Exit(d)` | `br` to the d-th enclosing `Block` or `Loop`, counting only those two; the generator keeps a stack of the open wasm labels and their kinds to find the index |
| `Cond(test, a, b)` | `if ... else ... end` |
| `Switch(value, arms, otherwise)` | One block for each arm inside one for `otherwise` inside one for the exit; then `br_table` when the keys are small and dense, else a chain of comparisons. A 128-bit value is compared half by half |
| `Return(value)` | The value, then `br` to the block that wraps the whole body |
| `Abort(kind)` | `call rattle.abort` with the kind, then `unreachable` |
| `Unreachable`, and the end of a body | `unreachable` |

**Coroutines.** The function that resumes a coroutine has the entry `Resume(tag, local, labels)`: it loads
the tag from the coroutine's state and jumps to the `Label` statement of that number, which can lie inside
any nesting of `Cond`, `Switch`, `Block` and `Loop` (never inside a `WithStorage`). Upstream's generator
emits a jump. WebAssembly cannot jump into a block, so the function is steered there:

- The tag is copied to a wasm local, the target. A tag that no label has aborts.
- Each body that holds labels starts with a `br_table` on the target. It branches to just before the
  statement of that body that is the label or holds it, through blocks that end at those places, and
  falls through to the first statement for any other value.
- A `Cond` that holds the target in one of its bodies takes that body whatever its test says, and a
  `Switch` takes the arm that holds it.
- The `Label` statement sets the target to -1, so that from there on every one of these tests fails and
  the code runs as written. A loop that comes round again starts its body at the top.

Upstream lowers an `await` to a label inside a `Cond` on a constant `false`, followed by code that loads
the locals it needs from the coroutine's state, so nothing has to be kept between two calls. A function
with a label under a `WithStorage` or a `WithWitness` is compiled to a trap.

## 6. Generic functions and `dyn`

Upstream's baseline generator keeps one copy of a generic function, which reads a table of sizes, offsets
and callees built at run time by a runtime written in AnTT's assembly. Porting that runtime is a project of
its own. rattle-wasm copies instead: a function is compiled once for each list of concrete type arguments
with which it is reached. `layout::Types::instantiate` gives the environment in which the function's types
and terms have values, and every size, offset and callee is then a constant.

Copying alone cannot compile `dyn`, where the witness is known only at run time. Since the whole program
is present, rattle-wasm lists every witness whose table pointer the program takes:

- **Records.** A `TablePointer` of a witness is the address of an 8-byte record in the image that holds
  the witness's number. Two table pointers are equal exactly when they name the same witness, which gives
  `IsSame`.
- **Dispatch rows.** A method call on a table (`Method(FromTable(t), ...)` or `TablePart`) loads the
  witness's number, loads a function index from a row with one entry for each witness, and calls
  indirectly with the signature of the call site. `SizeFrom`, `AlignFrom`, `ReadConstant` and the table of
  a part use rows in the same way. A row belongs to a key, for example "method 2 of trait T", and an entry
  is 0 where the witness has no such method.
- **`WithWitness`.** The body is compiled once for each witness of the named trait, with the witness as
  a known term, and the number selects the copy.

The lists of witnesses and keys are found while compiling, and a row can only be filled once the list is
complete, so the driver repeats the whole compilation until a pass adds nothing. The first pass emits
`unreachable` where it lacks a row.

What this costs: code size grows with the number of instances, and a row has an entry for every witness of
the program, whatever its trait. Both have open tasks.

**A function that calls itself at a growing type.** `fn build<T>(n: u8)` that calls `build::<Left<T>>(n - 1)`
names a new type at each level, so copying never ends, while upstream's one copy handles any depth. Here a
function's requests for further copies of itself wait in a line of their own and are compiled in turn after
everything else, and at most 1,024 wait for one function; the call that would need another becomes a trap.
So such a program compiles, and it runs while its recursion stays among the copies that exist: 1,024
levels for one call a level, 9 levels for two. Two functions that call each other at growing types are
not caught, and the tool does not end on such a program.

## 7. Imports

| Import | Type | Meaning |
|---|---|---|
| `rattle.abort` | `(i32)` | The program aborted. The kinds are 0 abort, 1 stack overflow, 2 heap overflow, 3 type overflow, 4 table overflow. A panic ends in kind 0 after its message was written. It does not return |
| `rattle.trap` | `(i32 address, i32 size)` | The program reached something this backend does not compile. The bytes are a message. It does not return |
| `rattle.remainder` | `(f64, f64) -> f64` | The remainder of a float division, with the sign of the dividend |
| `rattle.fused`, `rattle.fused_single` | `(f64, f64, f64) -> f64`, `(f32, f32, f32) -> f32` | Only in a program that reaches a `MulAdd`: the first times the second plus the third, rounded once. WebAssembly has no such instruction, so the host computes the exact value with big integers |
| `rattle.spawn` | `(i32 entry, i64 argument, i32 region, i32 size) -> i32` | Only in a program with threads: start a thread that calls the export `rattle_thread` with these values. The hosts keep at most 64 workers; a spawn beyond that waits for one to finish, and gives 0 if none does in ten seconds |
| `env.memory` | a shared memory | Only in a program with threads: the memory of all its threads |
| `sys.NAME` | `(i64, ...) -> i64` | The system call NAME of upstream's `std::os::linux`, with the arguments it is given there, each widened to `i64`. The result follows Linux: a negative number is an error code |

Only the system calls that the compiled program reaches are imported. The host in `host/` gives them the
meaning they have for a terminal program: descriptors 0, 1 and 2 are the terminal, `read` and `poll` take
keys, `write` draws, and there are clocks, sleeping, random bytes and the window size. Beside those it
keeps files (`host/files.mjs`) and pipes (`host/streams.mjs`) in its own memory, behind one table of
descriptors: a new descriptor gets the lowest free number, `dup2` and `fcntl` make a second number for
the same open file or pipe end, and closing descriptor 0 really closes it. In a program without threads
a read from an empty pipe that still has a writer returns `-EAGAIN`, since nothing could fill it; in a
program with threads it waits, unless the pipe was made with `O_NONBLOCK`. The files have a
working directory (`chdir`, `getcwd`), the mode they were created with, listings of a folder
(`getdents64`) and one device, `/dev/null`; an empty path is `-ENOENT` and an offset below zero
`-EINVAL`, as on Linux. `report`, which upstream's library uses for a panic's message, writes to whatever
descriptor 2 is at that moment. A call the host does not have returns `-ENOSYS`.

A `read` on descriptor 0 with nothing to read waits, as on a terminal in its usual mode. With the host
option `stdin: 'nowait'` (`--nowait` for the Node runner, `stdin=nowait` in the page's query) it returns 0
at once instead, as on a terminal set to `min 0 time 0`. A program with one thread that draws frames and
looks for keys between them needs that mode, since upstream's `std` has no call that changes the
terminal's mode.

In a browser the module runs in a worker, because a terminal program blocks: it sleeps, and it waits for
keys. The page and the worker share two buffers. Keys go into a ring that `read` and `poll` take from, and
`Atomics.wait` on it is how the worker blocks. Output goes to the page as messages, where a small terminal
(`host/terminal.mjs`) keeps a grid of cells and draws it on a canvas: cursor movement, erasing, 16, 256 and
24-bit colours, and the half-block characters drawn as rectangles. It answers a cursor position request,
which is how a program asks for the size, and when a program turns on key event reports (`CSI > flags u`)
the page sends each key press and release as `CSI code ; modifiers : event u`. Shared buffers need a cross-origin
isolated page, so `host/serve.mjs` sets the two headers. A page that is not isolated says so and does not
start the program. Running without shared memory, through JSPI, is an open task.

The Node runner and the page map the outcome to an exit status: the value `main` returns, the argument of
`exit_group`, 132 after an abort (the status of upstream's x86-64 programs after a panic), and 133 after a
trap.

## 8. What is not compiled

A lowering that cannot handle a construct returns an error with a reason. The statement it belongs to is
compiled to `rattle.trap` with the function's name and the reason, and the rest of the function is
compiled as usual. The build prints every such statement. So a program that never runs an unsupported
statement runs, and one that does stops with a message that names it.

**Vectors.** Sockets stay out, but SIMD does not, because upstream's library
reaches vector code from ordinary programs: searching a byte, checking that text is ASCII, comparing
slices. `src/vector.rs` compiles every `Statement::Vector` except the SHA-256 ones to scalar code, one
lane after another, with no `v128`. A vector is a value of class `Memory` with upstream's layout, lanes in
order. For `EachLane` and `AllOnesIf` the operand vectors' locals stand for one lane each while the
operation is lowered once for each lane by the same code that lowers it for scalars. Lanes of 128 bits
work only in `EachLane`, and a constant vector as an operand is refused.

**What the first programs needed beyond the planned scope.** The plan for v0 left out threads, SIMD,
files, sockets and coroutines unless the game needed one. What turned out to be needed, and the least that
was done for each:

- Vectors, as above: every program reaches them, even one that only prints a line.
- Arguments and the environment (section 7): the game reads both.
- A read of standard input that does not wait, and `sched_getaffinity` with one processor: the game's
  single-thread mode asks for both.
- In the page's terminal, the cursor position report and key events with releases: the game asks the
  terminal for its size and for key releases.

Threads, files, sockets and coroutines were not needed for that: the game runs with `--single`, and
without `--save` it opens no file, though the module imports the calls. Files in the host's memory,
threads and coroutines came later, for upstream's test programs and for the game's render threads.

## 9. What follows upstream's baseline generator, and what does not

No source text was copied. These parts of its structure were followed, from its README and from reading
`compiler/backend/codegen/baseline/src`:

- One pass over the MIR of a function, statement by statement, with no intermediate form and no
  optimization.
- Values of aggregate type live in the frame, and a function's frame has room for all its branches.
- Layouts, field offsets, tags and niches come from the `layout` crate, never from this code.
- The split of the generator into the same concerns: calls, places, numbers, long (128-bit) numbers,
  intrinsics, statics, statements.
- A construct with no code is refused by name, not approximated.

These differ:

- Scalars are wasm locals, not frame slots.
- Generic code is copied for each instance, and there are no run-time tables, recipes or thunks.
- Structured control flow is emitted as is. The baseline generator computes jumps.
- There is no proof of anything in this repository.

The meaning of each construct was taken from the interpreter (`compiler/interpreter`), which upstream names
as the reference.

## 10. Known differences from MIR's meaning

- A NaN's sign and payload are whatever WebAssembly produces. MIR lets the implementation choose
  (`ChooseBits`, mode `AnyNan`).
- Arithmetic in mode `Strict` wraps on overflow, and an exact cast that loses bits truncates. MIR calls
  both faults, so a proved program has none. Division by zero traps.
- In a program that never spawns there is one thread: atomics are plain loads and stores, `Wake` does
  nothing, a `Wait` with a timeout returns at once, and a `Wait` without one traps if it would block.
- All atomic accesses are sequentially consistent, whatever ordering MIR names, and a `Fence` is nothing.
- An atomic access at an address that is not a multiple of its size traps.
- A stack overflow ends the program with status 132, like any abort. Upstream's x86-64 programs end with
  133 after one.
- The stack of the main thread is 8 MiB whatever the host's limit is, and a program that needs more than
  4 GiB of memory aborts with a heap overflow.
- Out-of-bounds accesses below 4 GiB that hit unmapped memory trap. Others read or write whatever is
  there. MIR calls both faults.
