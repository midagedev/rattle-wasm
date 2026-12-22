mod support;

use mir::{BinaryOp, BodyBuf, FunctionRef, Intrinsic, List, Mode, Ordering, Place, Rvalue, Statement, SystemCall, Ty};
use rattle_wasm::compiler::{Compiler, Options, CELL_LOCK};
use support::*;

fn intrinsic<'a>(target: u32, name: Intrinsic<'a>, operands: &'a [mir::Operand]) -> Statement<'a> {
    Statement::Assign(target, Rvalue::Intrinsic(name, List::new(operands)))
}

fn fetch(operator: BinaryOp, ty: Ty) -> Intrinsic<'static> {
    Intrinsic::Fetch(operator, Ordering::SeqCst, ty)
}

fn worker(case: &mut Case) {
    let mut work = Fun::new(&[Ty::RawPointer], Ty::Unit, &[U32, Ty::RawPointer, U32, Ty::Unit]);
    work.body.push(&intrinsic(1, fetch(BinaryOp::Add(Mode::Wrapping), U32), &[l(0), c(U32, 5)]));
    work.body.push(&intrinsic(2, Intrinsic::Offset, &[l(0), c(I64, 4)]));
    work.body.push(&intrinsic(3, fetch(BinaryOp::Add(Mode::Wrapping), U32), &[l(2), c(U32, 1)]));
    work.body.push(&intrinsic(4, Intrinsic::Wake, &[l(2)]));
    work.body.push(&Statement::Return(l(4)));
    case.add("work", work);
}

#[test]
fn threads_add_to_a_sum_and_wake_the_waiter() {
    let mut case = Case::new("threads_add");
    let work = case.id("work");
    worker(&mut case);

    let mut main = Fun::new(
        &[],
        U8,
        &[Ty::RawPointer, Ty::RawPointer, Ty::Bool, Ty::RawPointer, U32, Ty::Bool, Ty::Unit, U32, U32, U32, U8],
    );
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&Statement::Assign(1, Rvalue::FunctionPointer(FunctionRef::Function(work, List::empty()))));
    main.body.push(&intrinsic(3, Intrinsic::Offset, &[l(0), c(I64, 4)]));
    let mut started = 0;
    while started < 5 {
        main.body.push(&intrinsic(2, Intrinsic::Spawn, &[l(1), l(0), c(U64, 0)]));
        let mut refused = BodyBuf::new();
        let mut fine = BodyBuf::new();
        refused.push(&Statement::Return(c(U8, 201)));
        main.body.push_cond(l(2), &mut fine, &mut refused);
        started += 1;
    }
    let mut inner = BodyBuf::new();
    inner.push(&intrinsic(4, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(3)]));
    inner.push(&Statement::Assign(5, Rvalue::Binary(BinaryOp::Gt, U32, l(4), c(U32, 4))));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    let mut stay = BodyBuf::new();
    inner.push_cond(l(5), &mut leave, &mut stay);
    inner.push(&intrinsic(6, Intrinsic::Wait, &[l(3), l(4)]));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut inner);
    main.body.push_block(&mut looped);

    main.body.push(&intrinsic(7, Intrinsic::Swap(Ordering::SeqCst, U32), &[l(0), c(U32, 40)]));
    main.body.push(&intrinsic(8, Intrinsic::CompareExchange(Ordering::SeqCst, U32), &[l(0), c(U32, 40), c(U32, 2)]));
    main.body.push(&intrinsic(9, fetch(BinaryOp::Max(Mode::Wrapping), U32), &[l(0), c(U32, 9)]));
    main.body.push(&Statement::Assign(7, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U32, l(7), l(8))));
    main.body.push(&Statement::Assign(7, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U32, l(7), l(9))));
    main.body.push(&intrinsic(9, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(0)]));
    main.body.push(&Statement::Assign(7, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U32, l(7), l(9))));
    main.body.push(&Statement::Assign(10, Rvalue::TruncatingCast(U32, U8, l(7))));
    main.body.push(&Statement::Return(l(10)));
    case.add("main", main);
    assert_eq!(case.status(), 25 + 40 + 2 + 9);
}

#[test]
fn maps_a_block_that_another_thread_freed() {
    let mut case = Case::new("threads_free_a_block");
    let work = case.id("work");
    let size = 3 * 1024 * 1024;
    let mut frees = Fun::new(&[Ty::RawPointer], Ty::Unit, &[Ty::RawPointer, U32, Ty::Unit]);
    frees.body.push(&Statement::Assign(1, Rvalue::Load(typed(0, Ty::RawPointer))));
    frees.body.push(&intrinsic(3, Intrinsic::UnmapPages, &[l(1), c(U64, size)]));
    frees.body.push(&intrinsic(1, Intrinsic::Offset, &[l(0), c(I64, 8)]));
    frees.body.push(&intrinsic(2, Intrinsic::Swap(Ordering::SeqCst, U32), &[l(1), c(U32, 1)]));
    frees.body.push(&intrinsic(3, Intrinsic::Wake, &[l(1)]));
    frees.body.push(&Statement::Return(l(3)));
    case.add("work", frees);

    let mut main = Fun::new(
        &[],
        U8,
        &[Ty::RawPointer, Ty::RawPointer, Ty::RawPointer, Ty::Bool, U32, Ty::Unit, U64, U64, U8],
    );
    main.body.push(&intrinsic(1, Intrinsic::MapPages, &[c(U64, size)]));
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&Statement::Store(at(1), c(U32, 77)));
    main.body.push(&Statement::Store(typed(0, Ty::RawPointer), l(1)));
    main.body.push(&Statement::Assign(2, Rvalue::FunctionPointer(FunctionRef::Function(work, List::empty()))));
    main.body.push(&intrinsic(3, Intrinsic::Spawn, &[l(2), l(0), c(U64, 0)]));
    main.body.push(&intrinsic(2, Intrinsic::Offset, &[l(0), c(I64, 8)]));
    let mut inner = BodyBuf::new();
    inner.push(&intrinsic(4, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(2)]));
    inner.push(&Statement::Assign(3, Rvalue::Binary(BinaryOp::Eq, U32, l(4), c(U32, 1))));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    let mut stay = BodyBuf::new();
    inner.push_cond(l(3), &mut leave, &mut stay);
    inner.push(&intrinsic(5, Intrinsic::Wait, &[l(2), l(4)]));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut inner);
    main.body.push_block(&mut looped);
    main.body.push(&intrinsic(6, Intrinsic::Addr, &[l(1)]));
    main.body.push(&intrinsic(1, Intrinsic::MapPages, &[c(U64, size)]));
    main.body.push(&intrinsic(7, Intrinsic::Addr, &[l(1)]));
    main.body.push(&Statement::Assign(3, Rvalue::Binary(BinaryOp::Eq, U64, l(6), l(7))));
    let mut same = BodyBuf::new();
    let mut moved = BodyBuf::new();
    moved.push(&Statement::Return(c(U8, 201)));
    main.body.push_cond(l(3), &mut same, &mut moved);
    main.body.push(&Statement::Assign(4, Rvalue::Load(at(1))));
    main.body.push(&Statement::Assign(8, Rvalue::TruncatingCast(U32, U8, l(4))));
    main.body.push(&Statement::Return(l(8)));
    case.add("main", main);
    assert_eq!(case.status(), 0);
}

#[test]
fn maps_at_the_end_that_an_unmapping_stored() {
    let mut case = Case::new("threads_store_the_end");
    let work = case.id("work");
    worker(&mut case);
    let mut main = Fun::new(&[], U8, &[Ty::RawPointer, U64, U64, Ty::Unit, Ty::Bool, Ty::RawPointer]);
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&intrinsic(1, Intrinsic::Addr, &[l(0)]));
    main.body.push(&intrinsic(3, Intrinsic::UnmapPages, &[l(0), c(U64, 65536)]));
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&intrinsic(2, Intrinsic::Addr, &[l(0)]));
    main.body.push(&Statement::Assign(4, Rvalue::Binary(BinaryOp::Eq, U64, l(1), l(2))));
    let mut same = BodyBuf::new();
    let mut moved = BodyBuf::new();
    moved.push(&Statement::Return(c(U8, 201)));
    main.body.push_cond(l(4), &mut same, &mut moved);
    main.body.push(&Statement::Assign(5, Rvalue::FunctionPointer(FunctionRef::Function(work, List::empty()))));
    main.body.push(&intrinsic(4, Intrinsic::Spawn, &[l(5), l(0), c(U64, 0)]));
    main.body.push(&Statement::Return(c(U8, 0)));
    case.add("main", main);
    assert_eq!(case.status(), 0);
}

fn wait_for(body: &mut BodyBuf, word: u32, least: u64, seen: u32, done: u32, nothing: u32) {
    let mut inner = BodyBuf::new();
    inner.push(&intrinsic(seen, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(word)]));
    inner.push(&Statement::Assign(done, Rvalue::Binary(BinaryOp::Ge, U32, l(seen), c(U32, least))));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    let mut stay = BodyBuf::new();
    inner.push_cond(l(done), &mut leave, &mut stay);
    inner.push(&intrinsic(nothing, Intrinsic::Wait, &[l(word), l(seen)]));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut inner);
    body.push_block(&mut looped);
}

fn tell(body: &mut BodyBuf, word: u32, value: u64, before: u32, nothing: u32) {
    body.push(&intrinsic(before, Intrinsic::Swap(Ordering::SeqCst, U32), &[l(word), c(U32, value)]));
    body.push(&intrinsic(nothing, Intrinsic::Wake, &[l(word)]));
}

fn helper_against_the_lock(name: &str, unmaps: bool, lock: u64) -> Case {
    let mut case = Case::new(name);
    let work = case.id("work");
    let size = 65536;
    let turns = [Ty::RawPointer, Ty::RawPointer, U32, Ty::Bool, Ty::Unit, Ty::RawPointer];
    let mut helps = Fun::new(&[Ty::RawPointer], Ty::Unit, &turns);
    helps.body.push(&intrinsic(1, Intrinsic::Offset, &[l(0), c(I64, 4)]));
    helps.body.push(&intrinsic(2, Intrinsic::Offset, &[l(0), c(I64, 8)]));
    helps.body.push(&Statement::Assign(6, Rvalue::Load(typed(2, Ty::RawPointer))));
    tell(&mut helps.body, 1, 1, 3, 5);
    wait_for(&mut helps.body, 0, 1, 3, 4, 5);
    tell(&mut helps.body, 1, 2, 3, 5);
    if unmaps {
        helps.body.push(&intrinsic(5, Intrinsic::UnmapPages, &[l(6), c(U64, size)]));
    } else {
        helps.body.push(&intrinsic(6, Intrinsic::MapPages, &[c(U64, size)]));
    }
    tell(&mut helps.body, 1, 3, 3, 5);
    helps.body.push(&Statement::Return(l(5)));
    case.add("work", helps);

    let mut main = Fun::new(
        &[],
        U8,
        &[Ty::RawPointer, Ty::RawPointer, Ty::RawPointer, U32, Ty::Bool, Ty::Unit, Ty::RawPointer, Ty::RawPointer],
    );
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, size)]));
    main.body.push(&intrinsic(6, Intrinsic::MapPages, &[c(U64, size)]));
    main.body.push(&intrinsic(1, Intrinsic::Offset, &[l(0), c(I64, 4)]));
    main.body.push(&intrinsic(2, Intrinsic::Offset, &[l(0), c(I64, 8)]));
    main.body.push(&Statement::Store(typed(2, Ty::RawPointer), l(6)));
    main.body.push(&intrinsic(7, Intrinsic::WithExposedProvenance, &[c(U64, lock)]));
    main.body.push(&Statement::Assign(2, Rvalue::FunctionPointer(FunctionRef::Function(work, List::empty()))));
    main.body.push(&intrinsic(4, Intrinsic::Spawn, &[l(2), l(0), c(U64, 0)]));
    wait_for(&mut main.body, 1, 1, 3, 4, 5);
    main.body.push(&intrinsic(3, Intrinsic::Swap(Ordering::SeqCst, U32), &[l(7), c(U32, 1)]));
    tell(&mut main.body, 0, 1, 3, 5);
    wait_for(&mut main.body, 1, 2, 3, 4, 5);
    main.body.push(&intrinsic(5, Intrinsic::Wait, &[l(1), c(U32, 2), c(U64, 300_000_000)]));
    main.body.push(&intrinsic(3, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(1)]));
    main.body.push(&Statement::Assign(4, Rvalue::Binary(BinaryOp::Eq, U32, l(3), c(U32, 2))));
    let mut waits = BodyBuf::new();
    let mut passes = BodyBuf::new();
    passes.push(&Statement::Return(c(U8, 201)));
    main.body.push_cond(l(4), &mut waits, &mut passes);
    tell(&mut main.body, 7, 0, 3, 5);
    wait_for(&mut main.body, 1, 3, 3, 4, 5);
    main.body.push(&Statement::Return(c(U8, 0)));
    case.add("main", main);
    case
}

fn address_of_the_lock(case: &Case) -> u64 {
    let mut compiler = Compiler::new(&case.program, Options::new());
    assert!(compiler.build(case.id("main")).is_ok());
    u64::from(compiler.cells + CELL_LOCK)
}

#[test]
fn waits_for_the_lock_before_it_maps_or_unmaps() {
    for (name, unmaps) in [("threads_lock_a_map", false), ("threads_lock_an_unmap", true)] {
        let lock = address_of_the_lock(&helper_against_the_lock(name, unmaps, 0));
        let case = helper_against_the_lock(name, unmaps, lock);
        assert_eq!(address_of_the_lock(&case), lock);
        assert_eq!(case.status(), 0, "{name}");
    }
}

fn typed(pointer: u32, ty: Ty) -> Place<'static> {
    Place {
        pointer: l(pointer),
        ty,
        projections: List::empty(),
    }
}

fn call<'a>(target: u32, name: &'static [u8], operands: &'a [mir::Operand]) -> Statement<'a> {
    intrinsic(target, Intrinsic::SystemCall(SystemCall::new(name)), operands)
}

fn at(pointer: u32) -> Place<'static> {
    Place {
        pointer: l(pointer),
        ty: U32,
        projections: List::empty(),
    }
}

#[test]
fn a_thread_writes_a_pipe_that_the_main_thread_reads() {
    let mut case = Case::new("threads_share_a_pipe");
    let work = case.id("work");
    let mut writes = Fun::new(&[Ty::RawPointer], Ty::Unit, &[Ty::RawPointer, U32, Ty::RawPointer, I64, Ty::Unit]);
    writes.body.push(&intrinsic(1, Intrinsic::Offset, &[l(0), c(I64, 4)]));
    writes.body.push(&Statement::Assign(2, Rvalue::Load(at(1))));
    writes.body.push(&intrinsic(3, Intrinsic::Offset, &[l(0), c(I64, 32)]));
    writes.body.push(&Statement::Store(at(3), c(U32, 0x6c6c_6568)));
    writes.body.push(&call(4, b"write", &[l(2), l(3), c(U64, 4)]));
    writes.body.push(&call(4, b"close", &[l(2)]));
    writes.body.push(&intrinsic(5, Intrinsic::Wake, &[l(0)]));
    writes.body.push(&Statement::Return(l(5)));
    case.add("work", writes);

    let mut main = Fun::new(
        &[],
        U8,
        &[Ty::RawPointer, Ty::RawPointer, Ty::Bool, I64, Ty::RawPointer, I64, U32, U8],
    );
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&call(3, b"pipe", &[l(0)]));
    main.body.push(&Statement::Assign(6, Rvalue::Load(at(0))));
    main.body.push(&Statement::Assign(1, Rvalue::FunctionPointer(FunctionRef::Function(work, List::empty()))));
    main.body.push(&intrinsic(2, Intrinsic::Spawn, &[l(1), l(0), c(U64, 0)]));
    let mut refused = BodyBuf::new();
    let mut fine = BodyBuf::new();
    refused.push(&Statement::Return(c(U8, 201)));
    main.body.push_cond(l(2), &mut fine, &mut refused);
    main.body.push(&intrinsic(4, Intrinsic::Offset, &[l(0), c(I64, 64)]));
    main.body.push(&call(5, b"read", &[l(6), l(4), c(U64, 16)]));
    main.body.push(&call(3, b"read", &[l(6), l(4), c(U64, 16)]));
    main.body.push(&Statement::Assign(5, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), I64, l(5), l(3))));
    main.body.push(&call(3, b"write", &[c(U32, 1), l(4), c(U64, 4)]));
    main.body.push(&Statement::Assign(5, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), I64, l(5), l(3))));
    main.body.push(&Statement::Assign(7, Rvalue::TruncatingCast(I64, U8, l(5))));
    main.body.push(&Statement::Return(l(7)));
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.stdout, "hell");
    assert_eq!(outcome.status, 4 + 0 + 4);
}

#[test]
fn a_program_without_a_spawn_keeps_its_own_memory() {
    let mut case = Case::new("no_spawn");
    let mut main = Fun::new(&[], U8, &[Ty::RawPointer, U32, U8]);
    main.body.push(&intrinsic(0, Intrinsic::MapPages, &[c(U64, 65536)]));
    main.body.push(&intrinsic(1, fetch(BinaryOp::Add(Mode::Wrapping), U32), &[l(0), c(U32, 7)]));
    main.body.push(&intrinsic(1, Intrinsic::AtomicLoad(Ordering::SeqCst, U32), &[l(0)]));
    main.body.push(&Statement::Assign(2, Rvalue::TruncatingCast(U32, U8, l(1))));
    main.body.push(&Statement::Return(l(2)));
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 7);
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/cases/no_spawn.wasm");
    let bytes = std::fs::read(path).unwrap();
    assert!(!contains(&bytes, b"rattle_thread"));
    assert!(!contains(&bytes, b"env"));
}

fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}
