mod support;

use mir::{BinaryOp, BodyBuf, FunctionRef, Intrinsic, List, Mode, Ordering, Place, Rvalue, Statement, SystemCall, Ty};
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
