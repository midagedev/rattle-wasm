mod support;

use mir::{
    ArmBuf, BinaryOp, BodyBuf, Constant, ConstantBuf, Declaration, FunctionRef, GenericArg, Generics, Impl,
    ImplConstant, Intrinsic, List, Mode, Operand, Ordering, Place, Projection, Repr, Rvalue, Statement, Static, Term,
    TermBuf, Ty, TypeDefinition, VariantBuf, VectorOp,
};
use rattle_wasm::compiler::{Compiler, Options};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use support::*;

const MARK: u64 = 0x1122_3344_5566_7788;

fn add(target: u32, a: Operand, b: Operand) -> Statement<'static> {
    Statement::Assign(target, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U64, a, b))
}

fn call<'a>(target: u32, id: base::ItemId, operands: &'a [Operand]) -> Statement<'a> {
    Statement::Call(target, FunctionRef::Function(id, List::empty()), List::new(operands))
}

fn at<'a>(target: u32, spot: Ty, operands: &'a [Operand]) -> Statement<'a> {
    Statement::Assign(target, Rvalue::Construct(spot, 1, List::new(operands)))
}

fn finish(body: &mut BodyBuf, wide: u32, narrow: u32) {
    body.push(&Statement::Assign(narrow, Rvalue::TruncatingCast(U64, U8, l(wide))));
    body.push(&Statement::Return(l(narrow)));
}

struct Spots {
    kind: base::ItemId,
    base: base::ItemId,
    other: base::ItemId,
    look: base::ItemId,
}

impl Spots {
    fn ty(&self, terms: &mut TermBuf) -> Ty {
        Ty::Term(terms.push(&Term::Named(self.kind, List::empty())))
    }
}

fn spots(case: &mut Case) -> Spots {
    let kind = case.enumeration("Spot", &[&[], &[Ty::NonNull, U64]]);
    let (base, other) = (case.id("BASE"), case.id("OTHER"));
    for (name, id, number) in [("BASE", base, 40), ("OTHER", other, 70)] {
        let initial = Constant::Scalar(U64, number);
        let found = Static { id, terms: List::empty(), ty: U64, initial, writable: false };
        case.declare(name, &Declaration::Static(found));
    }
    let found = Spots { kind, base, other, look: case.id("look") };
    let mut look = Fun::new(&[], U64, &[U32, Ty::Bool, Ty::NonNull, U64, U64]);
    let spot = found.ty(&mut look.terms);
    look.params = vec![spot];
    look.body.push(&Statement::Assign(1, Rvalue::VariantOf(l(0))));
    look.body.push(&Statement::Assign(2, Rvalue::Binary(BinaryOp::Eq, U32, l(1), c(U32, 0))));
    let mut unknown = BodyBuf::new();
    unknown.push(&Statement::Return(c(U64, 3)));
    look.body.push_cond(l(2), &mut unknown, &mut BodyBuf::new());
    look.body.push(&Statement::Assign(3, Rvalue::Extract(l(0), 1, 0)));
    let place = Place { pointer: l(3), ty: U64, projections: List::empty() };
    look.body.push(&Statement::Assign(4, Rvalue::Load(place)));
    look.body.push(&Statement::Assign(5, Rvalue::Extract(l(0), 1, 1)));
    look.body.push(&add(4, l(4), l(5)));
    look.body.push(&Statement::Return(l(4)));
    case.add("look", look);
    found
}

fn empty_witness(case: &mut Case, trait_id: base::ItemId) -> base::ItemId {
    let found = Impl {
        generics: Generics { parameter_count: 0, terms: List::empty() },
        trait_id,
        parts: List::empty(),
        methods: List::empty(),
        constants: List::empty(),
    };
    case.declare("one", &Declaration::Impl(found))
}

fn module(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("cases").join(format!("{name}.wasm"))
}

fn text_of(name: &str, function: &str) -> String {
    let printed = Command::new("wasm-tools").arg("print").arg(module(name)).output().unwrap();
    let text = String::from_utf8(printed.stdout).unwrap();
    let start = text.find(&format!("(func ${function} ")).expect("the function has its name");
    let length = text[start..].find("\n  )\n").expect("the function ends");
    String::from(&text[start..start + length])
}

#[test]
fn a_constant_enum_is_passed_from_the_image() {
    let mut case = Case::new("constant_from_the_image");
    let known = spots(&mut case);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, spot, U64, spot, U64, U8];
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    main.body.push(&at(1, spot, &[l(0), c(U64, 2)]));
    main.body.push(&call(2, known.look, &[l(1)]));
    main.body.push(&Statement::Assign(3, Rvalue::Construct(spot, 0, List::empty())));
    main.body.push(&call(4, known.look, &[l(3)]));
    main.body.push(&add(2, l(2), l(4)));
    finish(&mut main.body, 2, 5);
    case.add("main", main);
    assert_eq!(case.status(), 42 + 3);
    let text = text_of("constant_from_the_image", "main");
    assert!(!text.contains(".store"), "{text}");
    assert!(!text.contains("global.set"), "{text}");
}

#[test]
fn a_callee_that_assigns_its_parameter_leaves_the_constant() {
    let mut case = Case::new("constant_and_an_assigned_parameter");
    let known = spots(&mut case);
    let change_id = case.id("change");
    let mut change = Fun::new(&[], U64, &[]);
    let spot = known.ty(&mut change.terms);
    change.params = vec![spot];
    change.vars = vec![Ty::NonNull, U64, U64];
    change.body.push(&Statement::Assign(1, Rvalue::StaticPointer(known.base)));
    change.body.push(&call(2, known.look, &[l(0)]));
    change.body.push(&at(0, spot, &[l(1), c(U64, 10)]));
    change.body.push(&call(3, known.look, &[l(0)]));
    change.body.push(&add(2, l(2), l(3)));
    change.body.push(&Statement::Return(l(2)));
    case.add("change", change);

    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, spot, U64, U64, U8];
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    main.body.push(&at(1, spot, &[l(0), c(U64, 1)]));
    main.body.push(&call(2, change_id, &[l(1)]));
    main.body.push(&call(3, change_id, &[l(1)]));
    main.body.push(&add(2, l(2), l(3)));
    finish(&mut main.body, 2, 4);
    case.add("main", main);
    assert_eq!(case.status(), 2 * (41 + 50));
}

#[test]
fn a_local_that_two_arms_assign_keeps_both_values() {
    let mut case = Case::new("constant_in_two_arms");
    let known = spots(&mut case);
    let choose_id = case.id("choose");
    let mut choose = Fun::new(&[Ty::Bool], U64, &[]);
    let spot = known.ty(&mut choose.terms);
    choose.vars = vec![Ty::NonNull, spot, U64];
    choose.body.push(&Statement::Assign(1, Rvalue::StaticPointer(known.base)));
    let mut on_true = BodyBuf::new();
    on_true.push(&at(2, spot, &[l(1), c(U64, 1)]));
    let mut on_false = BodyBuf::new();
    on_false.push(&at(2, spot, &[l(1), c(U64, 20)]));
    choose.body.push_cond(l(0), &mut on_true, &mut on_false);
    choose.body.push(&call(3, known.look, &[l(2)]));
    choose.body.push(&Statement::Return(l(3)));
    case.add("choose", choose);

    let mut main = Fun::new(&[], U8, &[U64, U64, U8]);
    main.body.push(&call(0, choose_id, &[c(Ty::Bool, 1)]));
    main.body.push(&call(1, choose_id, &[c(Ty::Bool, 0)]));
    main.body.push(&add(0, l(0), l(1)));
    finish(&mut main.body, 0, 2);
    case.add("main", main);
    assert_eq!(case.status(), 41 + 60);
}

#[test]
fn a_pointer_that_two_arms_assign_keeps_both_values() {
    let mut case = Case::new("constant_pointer_in_two_arms");
    let known = spots(&mut case);
    let choose_id = case.id("choose");
    let mut choose = Fun::new(&[Ty::Bool], U64, &[]);
    let spot = known.ty(&mut choose.terms);
    choose.vars = vec![Ty::NonNull, spot, U64];
    let mut on_true = BodyBuf::new();
    on_true.push(&Statement::Assign(1, Rvalue::StaticPointer(known.base)));
    let mut on_false = BodyBuf::new();
    on_false.push(&Statement::Assign(1, Rvalue::StaticPointer(known.other)));
    choose.body.push_cond(l(0), &mut on_true, &mut on_false);
    choose.body.push(&at(2, spot, &[l(1), c(U64, 1)]));
    choose.body.push(&call(3, known.look, &[l(2)]));
    choose.body.push(&Statement::Return(l(3)));
    case.add("choose", choose);

    let mut main = Fun::new(&[], U8, &[U64, U64, U8]);
    main.body.push(&call(0, choose_id, &[c(Ty::Bool, 1)]));
    main.body.push(&call(1, choose_id, &[c(Ty::Bool, 0)]));
    main.body.push(&add(0, l(0), l(1)));
    finish(&mut main.body, 0, 2);
    case.add("main", main);
    assert_eq!(case.status(), 41 + 71);
}

#[test]
fn a_loop_reads_a_constant_above_its_assignment() {
    let mut case = Case::new("constant_read_above");
    let known = spots(&mut case);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, spot, U64, U64, Ty::Bool, U8];
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    main.body.push(&Statement::Assign(2, Rvalue::Operand(c(U64, 0))));
    let mut round = BodyBuf::new();
    round.push(&Statement::Assign(4, Rvalue::Binary(BinaryOp::Eq, U64, l(2), c(U64, 1))));
    let mut second = BodyBuf::new();
    second.push(&call(3, known.look, &[l(1)]));
    second.push(&Statement::Exit(1));
    round.push_cond(l(4), &mut second, &mut BodyBuf::new());
    round.push(&at(1, spot, &[l(0), c(U64, 5)]));
    round.push(&add(2, l(2), c(U64, 1)));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut round);
    main.body.push_block(&mut looped);
    finish(&mut main.body, 3, 5);
    case.add("main", main);
    assert_eq!(case.status(), 45);
}

#[test]
fn the_copies_of_a_generic_function_share_a_constant() {
    let mut case = Case::new("constant_in_copies");
    let known = spots(&mut case);
    let pass_id = case.id("pass");
    let mut pass = Fun::new(&[], U64, &[U64]);
    let spot = known.ty(&mut pass.terms);
    pass.params = vec![spot];
    pass.body.push(&call(1, known.look, &[l(0)]));
    pass.body.push(&Statement::Return(l(1)));
    case.add("pass", pass);
    let measure_id = case.id("measure");
    let mut measure = Fun::new(&[], U64, &[]);
    measure.generics = 1;
    let spot = Ty::Term(measure.terms.push(&Term::Named(known.kind, List::empty())) + 1);
    measure.vars = vec![Ty::NonNull, spot, U64, U64];
    measure.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    measure.body.push(&at(1, spot, &[l(0), c(U64, MARK)]));
    measure.body.push(&call(2, pass_id, &[l(1)]));
    measure.body.push(&Statement::Assign(3, Rvalue::SizeOf(Ty::Term(0))));
    measure.body.push(&add(2, l(2), l(3)));
    measure.body.push(&Statement::Return(l(2)));
    case.add("measure", measure);

    let mut main = Fun::new(&[], U8, &[U64, U64, U8]);
    let small = main.terms.push(&Term::Type(U8));
    let large = main.terms.push(&Term::Type(U64));
    for (target, ty) in [(0, small), (1, large)] {
        let arguments = [GenericArg::Known(ty)];
        let callee = FunctionRef::Function(measure_id, List::new(&arguments));
        main.body.push(&Statement::Call(target, callee, List::empty()));
    }
    main.body.push(&add(0, l(0), l(1)));
    finish(&mut main.body, 0, 2);
    case.add("main", main);
    assert_eq!(case.status() as u64, (2 * (40 + MARK) + 1 + 8) & 0xff);
    let bytes = std::fs::read(module("constant_in_copies")).unwrap();
    let copies = bytes.windows(8).filter(|it| *it == MARK.to_le_bytes()).count();
    assert_eq!(copies, 1);
}

#[test]
fn a_constant_has_its_tag_after_a_second_pass() {
    let mut case = Case::new("constant_with_a_tag");
    let shape_id = case.enumeration("Shape", &[&[U64], &[U64], &[U64, U8]]);
    let empty = case.id("Empty");
    let one = empty_witness(&mut case, empty);
    let mut main = Fun::new(&[], U8, &[]);
    let table = main.terms.push(&Term::Impl(one, List::empty()));
    let shape = Ty::Term(main.terms.push(&Term::Named(shape_id, List::empty())));
    main.vars = vec![Ty::RawPointer, shape, U32, U8, U8];
    main.body.push(&Statement::Assign(0, Rvalue::TablePointer(table)));
    main.body.push(&Statement::Assign(
        1,
        Rvalue::Construct(shape, 2, List::new(&[c(U64, MARK), c(U8, 50)])),
    ));
    main.body.push(&Statement::Assign(2, Rvalue::VariantOf(l(1))));
    main.body.push(&Statement::Assign(3, Rvalue::TruncatingCast(U32, U8, l(2))));
    main.body.push(&Statement::Assign(4, Rvalue::Extract(l(1), 2, 1)));
    let sum = Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U8, l(3), l(4));
    main.body.push(&Statement::Assign(3, sum));
    main.body.push(&Statement::Return(l(3)));
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 52, "{}\n{}", outcome.stderr, outcome.report);
    assert!(outcome.report.contains("passes: 2"), "{}", outcome.report);
}

#[test]
fn a_pointer_parameter_is_not_a_constant_before_its_assignment() {
    let mut case = Case::new("constant_and_a_pointer_parameter");
    let known = spots(&mut case);
    let change_id = case.id("change");
    let mut change = Fun::new(&[Ty::NonNull], U64, &[]);
    let spot = known.ty(&mut change.terms);
    change.vars = vec![spot, U64];
    change.body.push(&at(1, spot, &[l(0), c(U64, 1)]));
    change.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.other)));
    change.body.push(&call(2, known.look, &[l(1)]));
    change.body.push(&Statement::Return(l(2)));
    case.add("change", change);

    let mut main = Fun::new(&[], U8, &[Ty::NonNull, U64, U8]);
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    main.body.push(&call(1, change_id, &[l(0)]));
    finish(&mut main.body, 1, 2);
    case.add("main", main);
    assert_eq!(case.status(), 41);
}

#[test]
fn a_vector_statement_assigns_over_a_constant() {
    let mut case = Case::new("constant_under_a_vector");
    let mut main = Fun::new(&[], U8, &[]);
    let array = Ty::Term(main.terms.push(&Term::FixedArray(U8, 16)));
    let bytes = Ty::Term(main.terms.push(&Term::FixedSimd(U8, 16)));
    main.vars = vec![array, bytes, U8];
    main.body.push(&Statement::Assign(0, Rvalue::Construct(array, 0, List::new(&[c(U8, 9); 16]))));
    main.body.push(&Statement::Vector(1, VectorOp::LaneIndices));
    main.body.push(&Statement::Vector(0, VectorOp::ToArray(l(1))));
    main.body.push(&Statement::Assign(2, Rvalue::Extract(l(0), 0, 5)));
    main.body.push(&Statement::Return(l(2)));
    case.add("main", main);
    assert_eq!(case.status(), 5);
}

#[test]
fn an_opened_witness_uses_constants_of_its_own() {
    let mut case = Case::new("constant_under_a_witness");
    let known = spots(&mut case);
    let empty = case.id("Empty");
    let one = empty_witness(&mut case, empty);
    let mut main = Fun::new(&[], U8, &[]);
    let table = main.terms.push(&Term::Impl(one, List::empty()));
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::RawPointer, Ty::NonNull, U64, U64, U8, spot];
    main.body.push(&Statement::Assign(0, Rvalue::TablePointer(table)));
    main.body.push(&Statement::Assign(1, Rvalue::StaticPointer(known.base)));
    main.body.push(&Statement::Assign(3, Rvalue::Operand(c(U64, 0))));
    for number in [1, 7] {
        let mut opened = BodyBuf::new();
        opened.push(&at(6, spot, &[l(1), c(U64, number)]));
        opened.push(&call(2, known.look, &[l(6)]));
        opened.push(&add(3, l(3), l(2)));
        main.body.push_witness(l(0), empty, &List::empty(), &List::new(&[spot]), &mut opened);
    }
    let mut opened = BodyBuf::new();
    opened.push(&at(5, spot, &[l(1), c(U64, 9)]));
    opened.push(&at(7, spot, &[l(1), c(U64, 0)]));
    opened.push(&call(2, known.look, &[l(7)]));
    opened.push(&add(3, l(3), l(2)));
    main.body.push_witness(l(0), empty, &List::empty(), &List::new(&[U64, spot]), &mut opened);
    main.body.push(&call(2, known.look, &[l(5)]));
    main.body.push(&add(3, l(3), l(2)));
    finish(&mut main.body, 3, 4);
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 41 + 47 + 40 + 49, "{}\n{}", outcome.stderr, outcome.report);
    assert!(outcome.report.contains("passes: 2"), "{}", outcome.report);
}

#[test]
fn a_thread_reads_a_constant() {
    let mut case = Case::new("constant_in_a_thread");
    let known = spots(&mut case);
    let work_id = case.id("work");
    let mut work = Fun::new(&[Ty::RawPointer], Ty::Unit, &[]);
    let spot = known.ty(&mut work.terms);
    work.vars = vec![Ty::NonNull, spot, U64, U32, Ty::Unit];
    work.body.push(&Statement::Assign(1, Rvalue::StaticPointer(known.base)));
    work.body.push(&at(2, spot, &[l(1), c(U64, 6)]));
    work.body.push(&call(3, known.look, &[l(2)]));
    work.body.push(&Statement::Assign(4, Rvalue::TruncatingCast(U64, U32, l(3))));
    work.body.push(&Statement::Assign(
        4,
        Rvalue::Intrinsic(Intrinsic::Swap(Ordering::SeqCst, U32), List::new(&[l(0), l(4)])),
    ));
    work.body.push(&Statement::Assign(5, Rvalue::Intrinsic(Intrinsic::Wake, List::new(&[l(0)]))));
    work.body.push(&Statement::Return(l(5)));
    case.add("work", work);

    let mut main = Fun::new(&[], U8, &[Ty::RawPointer, Ty::RawPointer, Ty::Bool, U32, Ty::Unit, U8]);
    let pages = [c(U64, 65536)];
    main.body.push(&Statement::Assign(0, Rvalue::Intrinsic(Intrinsic::MapPages, List::new(&pages))));
    let entry = FunctionRef::Function(work_id, List::empty());
    main.body.push(&Statement::Assign(1, Rvalue::FunctionPointer(entry)));
    let started = [l(1), l(0), c(U64, 0)];
    main.body.push(&Statement::Assign(2, Rvalue::Intrinsic(Intrinsic::Spawn, List::new(&started))));
    let mut round = BodyBuf::new();
    let load = Intrinsic::AtomicLoad(Ordering::SeqCst, U32);
    round.push(&Statement::Assign(3, Rvalue::Intrinsic(load, List::new(&[l(0)]))));
    round.push(&Statement::Assign(2, Rvalue::Binary(BinaryOp::Ne, U32, l(3), c(U32, 0))));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    round.push_cond(l(2), &mut leave, &mut BodyBuf::new());
    round.push(&Statement::Assign(4, Rvalue::Intrinsic(Intrinsic::Wait, List::new(&[l(0), l(3)]))));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut round);
    main.body.push_block(&mut looped);
    main.body.push(&Statement::Assign(5, Rvalue::TruncatingCast(U32, U8, l(3))));
    main.body.push(&Statement::Return(l(5)));
    case.add("main", main);
    assert_eq!(case.status(), 46);
}

struct Twice {
    case: Case,
    known: Spots,
    main: Fun,
    spot: Ty,
}

impl Twice {
    fn new(name: &str) -> Twice {
        let mut case = Case::new(name);
        let known = spots(&mut case);
        let mut main = Fun::new(&[], U8, &[]);
        let spot = known.ty(&mut main.terms);
        main.vars = vec![Ty::NonNull, spot, U64, U64, U8, Ty::RawPointer, spot];
        main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
        main.body.push(&at(1, spot, &[l(0), c(U64, 1)]));
        main.body.push(&call(2, known.look, &[l(1)]));
        Twice { case, known, main, spot }
    }

    fn second(&self) -> BodyBuf {
        let mut body = BodyBuf::new();
        body.push(&at(1, self.spot, &[l(0), c(U64, 20)]));
        body
    }

    fn check(mut self) {
        self.main.body.push(&call(3, self.known.look, &[l(1)]));
        self.main.body.push(&add(2, l(2), l(3)));
        finish(&mut self.main.body, 2, 4);
        self.case.add("main", self.main);
        assert_eq!(self.case.status(), 41 + 60);
    }
}

#[test]
fn a_call_assigns_over_a_constant() {
    let mut twice = Twice::new("constant_under_a_call");
    let give_id = twice.case.id("give");
    let mut give = Fun::new(&[], U64, &[]);
    let spot = twice.known.ty(&mut give.terms);
    give.result = spot;
    give.vars = vec![Ty::NonNull, spot];
    give.body.push(&Statement::Assign(0, Rvalue::StaticPointer(twice.known.base)));
    give.body.push(&at(1, spot, &[l(0), c(U64, 20)]));
    give.body.push(&Statement::Return(l(1)));
    twice.case.add("give", give);
    twice.main.body.push(&call(1, give_id, &[]));
    twice.check();
}

#[test]
fn an_operand_is_assigned_over_a_constant() {
    let mut twice = Twice::new("constant_under_an_operand");
    twice.main.body.push(&at(6, twice.spot, &[l(0), c(U64, 20)]));
    twice.main.body.push(&Statement::Assign(1, Rvalue::Operand(l(6))));
    twice.check();
}

#[test]
fn a_constant_of_a_trait_is_read_over_a_constant() {
    let mut twice = Twice::new("constant_under_a_trait_constant");
    let (given, holds) = (twice.case.id("GIVEN"), twice.case.id("Holds"));
    let mut terms = TermBuf::new();
    let spot = twice.known.ty(&mut terms);
    let mut fields = ConstantBuf::new();
    fields.push(&Constant::Static(twice.known.base, 0));
    fields.push(&Constant::Scalar(U64, 20));
    let mut whole = ConstantBuf::new();
    whole.push_aggregate(spot, 1, &mut fields);
    let initial = whole.as_constants().next().unwrap();
    let found = Static { id: given, terms: terms.as_list(), ty: spot, initial, writable: false };
    twice.case.declare("GIVEN", &Declaration::Static(found));
    let constants = [ImplConstant::InStatic(given)];
    let holder = Impl {
        generics: Generics { parameter_count: 0, terms: List::empty() },
        trait_id: holds,
        parts: List::empty(),
        methods: List::empty(),
        constants: List::new(&constants),
    };
    let holder = twice.case.declare("holder", &Declaration::Impl(holder));
    let witness = twice.main.terms.push(&Term::Impl(holder, List::empty()));
    twice.main.body.push(&Statement::ReadConstant(1, GenericArg::Known(witness), holds, 0));
    twice.check();
}

#[test]
fn a_switch_assigns_over_a_constant() {
    for (name, value) in [("constant_under_an_arm", 1), ("constant_under_an_otherwise", 2)] {
        let mut twice = Twice::new(name);
        let (mut second, mut nothing) = (twice.second(), BodyBuf::new());
        let mut arms = ArmBuf::new();
        if value == 1 {
            arms.push_arm(List::new(&[1]), &mut second);
            twice.main.body.push_switch(c(U32, value), &mut arms, &mut nothing);
        } else {
            arms.push_arm(List::new(&[1]), &mut nothing);
            twice.main.body.push_switch(c(U32, value), &mut arms, &mut second);
        }
        twice.check();
    }
}

#[test]
fn a_nested_body_assigns_over_a_constant() {
    let mut twice = Twice::new("constant_under_a_loop");
    let mut round = twice.second();
    round.push(&Statement::Exit(1));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut round);
    twice.main.body.push_block(&mut looped);
    twice.check();

    let mut twice = Twice::new("constant_under_a_block");
    let mut second = twice.second();
    twice.main.body.push_block(&mut second);
    twice.check();

    let mut twice = Twice::new("constant_under_storage");
    let mut second = twice.second();
    twice.main.body.push_storage(5, U64, &mut second);
    twice.check();

    let mut twice = Twice::new("constant_under_an_opened_witness");
    let empty = twice.case.id("Empty");
    let one = empty_witness(&mut twice.case, empty);
    let table = twice.main.terms.push(&Term::Impl(one, List::empty()));
    twice.main.body.push(&Statement::Assign(5, Rvalue::TablePointer(table)));
    let mut second = twice.second();
    twice.main.body.push_witness(l(5), empty, &List::empty(), &List::empty(), &mut second);
    twice.check();
}

#[test]
fn a_pointer_to_storage_is_not_a_constant() {
    let mut case = Case::new("constant_pointer_to_storage");
    let known = spots(&mut case);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, spot, U64, U8];
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(known.base)));
    let mut inner = BodyBuf::new();
    let place = Place { pointer: l(0), ty: U64, projections: List::empty() };
    inner.push(&Statement::Store(place, c(U64, 90)));
    inner.push(&at(1, spot, &[l(0), c(U64, 1)]));
    inner.push(&call(2, known.look, &[l(1)]));
    main.body.push_storage(0, U64, &mut inner);
    finish(&mut main.body, 2, 3);
    case.add("main", main);
    assert_eq!(case.status(), 91);
}

#[test]
fn a_constant_has_both_halves_of_128_bits() {
    let mut case = Case::new("constant_of_128_bits");
    let pair = case.structure("Pair", &[U64, U128]);
    let mut main = Fun::new(&[], U8, &[]);
    let pair = Ty::Term(main.terms.push(&Term::Named(pair, List::empty())));
    main.vars = vec![pair, U128, U128, U8];
    let fields = [c(U64, 3), Operand::constant(U128, (70 << 64) + 5)];
    main.body.push(&Statement::Assign(0, Rvalue::Construct(pair, 0, List::new(&fields))));
    main.body.push(&Statement::Assign(1, Rvalue::Extract(l(0), 0, 1)));
    let high = Rvalue::Binary(BinaryOp::Shr(Mode::Wrapping), U128, l(1), c(U128, 64));
    main.body.push(&Statement::Assign(2, high));
    let sum = Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U128, l(1), l(2));
    main.body.push(&Statement::Assign(1, sum));
    main.body.push(&Statement::Assign(3, Rvalue::TruncatingCast(U128, U8, l(1))));
    main.body.push(&Statement::Return(l(3)));
    case.add("main", main);
    assert_eq!(case.status(), 75);
}

#[test]
fn a_constant_for_a_scalar_is_a_trap() {
    let mut case = Case::new("constant_for_a_scalar");
    let known = spots(&mut case);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![U64, U8];
    main.body.push(&Statement::Assign(0, Rvalue::Construct(spot, 0, List::empty())));
    finish(&mut main.body, 0, 1);
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 133, "{}\n{}", outcome.stderr, outcome.report);
    assert!(outcome.report.contains("is assigned to a scalar"), "{}", outcome.report);
}

#[test]
fn a_constant_field_that_has_no_meaning_is_a_trap() {
    let mut case = Case::new("constant_with_an_aggregate_of_bits");
    let known = spots(&mut case);
    let mut variants = VariantBuf::new();
    variants.push(&List::new(&[U64, Ty::Term(0)]));
    let mut terms = TermBuf::new();
    known.ty(&mut terms);
    let definition = TypeDefinition {
        generics: Generics { parameter_count: 0, terms: terms.as_list() },
        variants: variants.as_list(),
        repr: Repr::default(),
        hides_niche: false,
    };
    let outer = case.declare("Outer", &Declaration::Type(definition));
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    let outer = Ty::Term(main.terms.push(&Term::Named(outer, List::empty())));
    main.vars = vec![outer, U64, U8];
    let fields = [c(U64, 3), c(spot, 5)];
    main.body.push(&Statement::Assign(0, Rvalue::Construct(outer, 0, List::new(&fields))));
    main.body.push(&Statement::Assign(1, Rvalue::Extract(l(0), 0, 0)));
    finish(&mut main.body, 1, 2);
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 133, "{}\n{}", outcome.stderr, outcome.report);
    assert!(outcome.report.contains("an aggregate constant has bits"), "{}", outcome.report);
}

struct Links {
    kind: base::ItemId,
    gone: base::ItemId,
}

impl Links {
    fn new(case: &mut Case) -> Links {
        Links { kind: case.structure("Link", &[Ty::NonNull, Ty::NonNull, U64]), gone: case.id("gone") }
    }

    fn ty(&self, terms: &mut TermBuf) -> Ty {
        Ty::Term(terms.push(&Term::Named(self.kind, List::empty())))
    }

    fn declare(&self, case: &mut Case, name: &str, next: base::ItemId, is_broken: bool, number: u128) {
        let mut terms = TermBuf::new();
        let ty = self.ty(&mut terms);
        let mut fields = ConstantBuf::new();
        fields.push(&Constant::Static(next, 0));
        if is_broken {
            fields.push(&Constant::Function(self.gone, List::empty()));
        } else {
            fields.push(&Constant::Scalar(Ty::NonNull, 8));
        }
        fields.push(&Constant::Scalar(U64, number));
        let mut whole = ConstantBuf::new();
        whole.push_aggregate(ty, 0, &mut fields);
        let initial = whole.as_constants().next().unwrap();
        let found = Static { id: case.id(name), terms: terms.as_list(), ty, initial, writable: false };
        case.declare(name, &Declaration::Static(found));
    }
}

fn load_field(target: u32, pointer: u32, ty: Ty, field: u32) -> Statement<'static> {
    let projections = List::new(Box::leak(Box::new([Projection::Field(0, field)])));
    Statement::Assign(target, Rvalue::Load(Place { pointer: l(pointer), ty, projections }))
}

#[test]
fn a_static_that_cannot_be_built_traps_at_each_use() {
    let mut case = Case::new("constant_of_a_broken_static");
    let known = spots(&mut case);
    let links = Links::new(&mut case);
    let broken = case.id("BROKEN");
    links.declare(&mut case, "BROKEN", broken, true, 1);
    let other_id = case.id("other");
    for name in ["other", "main"] {
        let mut fun = Fun::new(&[], U8, &[]);
        let spot = known.ty(&mut fun.terms);
        fun.vars = vec![Ty::NonNull, spot, U64, U8];
        fun.body.push(&Statement::Assign(0, Rvalue::StaticPointer(broken)));
        fun.body.push(&at(1, spot, &[l(0), c(U64, 1)]));
        fun.body.push(&call(2, known.look, &[l(1)]));
        fun.body.push(&call(3, other_id, &[]));
        finish(&mut fun.body, 2, 3);
        case.add(name, fun);
    }
    let outcome = case.run();
    assert_eq!(outcome.status, 133, "{}\n{}", outcome.stderr, outcome.report);
    assert_eq!(outcome.report.matches("no body for").count(), 2, "{}", outcome.report);
}

#[test]
fn a_static_that_names_a_broken_one_is_a_trap() {
    let mut case = Case::new("constant_of_a_broken_circle");
    let known = spots(&mut case);
    let links = Links::new(&mut case);
    let (left, right) = (case.id("LEFT"), case.id("RIGHT"));
    links.declare(&mut case, "LEFT", right, true, 1);
    links.declare(&mut case, "RIGHT", left, false, 2);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    let link = links.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, Ty::NonNull, spot, U64, U64, U8];
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(right)));
    main.body.push(&load_field(3, 0, link, 2));
    let mut unused = BodyBuf::new();
    unused.push(&Statement::Assign(1, Rvalue::StaticPointer(left)));
    unused.push(&at(2, spot, &[l(1), c(U64, 1)]));
    unused.push(&call(4, known.look, &[l(2)]));
    main.body.push_cond(c(Ty::Bool, 0), &mut unused, &mut BodyBuf::new());
    finish(&mut main.body, 3, 5);
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 133, "{}\n{}", outcome.stderr, outcome.report);
    assert_eq!(outcome.report.matches("no body for").count(), 2, "{}", outcome.report);
}

#[test]
fn a_static_is_built_again_after_a_broken_one() {
    let mut case = Case::new("constant_after_a_broken_static");
    let known = spots(&mut case);
    let links = Links::new(&mut case);
    let (broken, plain, nines) = (case.id("BROKEN"), case.id("PLAIN"), case.id("NINES"));
    let (reader, bounds) = (case.id("READER"), base::ItemId::input_bounds());
    links.declare(&mut case, "BROKEN", plain, true, 1);
    links.declare(&mut case, "READER", bounds, true, 1);
    links.declare(&mut case, "PLAIN", plain, false, 7);
    let mut terms = TermBuf::new();
    let array = Ty::Term(terms.push(&Term::FixedArray(U8, 256)));
    let mut element = ConstantBuf::new();
    element.push(&Constant::Scalar(U8, 9));
    let mut whole = ConstantBuf::new();
    whole.push_repeat(array, 256, &mut element);
    let initial = whole.as_constants().next().unwrap();
    let found = Static { id: nines, terms: terms.as_list(), ty: array, initial, writable: false };
    case.declare("NINES", &Declaration::Static(found));

    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    let link = links.ty(&mut main.terms);
    let array = Ty::Term(main.terms.push(&Term::FixedArray(U8, 256)));
    main.vars = vec![
        Ty::NonNull, Ty::NonNull, spot, spot, U64, Ty::NonNull, Ty::NonNull, Ty::NonNull, U64, U8, Ty::Bool, U64,
    ];
    let mut unused = BodyBuf::new();
    unused.push(&Statement::Assign(0, Rvalue::StaticPointer(broken)));
    unused.push(&at(2, spot, &[l(0), c(U64, 1)]));
    unused.push(&call(4, known.look, &[l(2)]));
    unused.push(&Statement::Assign(1, Rvalue::StaticPointer(reader)));
    unused.push(&at(3, spot, &[l(1), c(U64, 1)]));
    unused.push(&call(4, known.look, &[l(3)]));
    main.body.push_cond(c(Ty::Bool, 0), &mut unused, &mut BodyBuf::new());
    main.body.push(&Statement::Assign(5, Rvalue::StaticPointer(nines)));
    main.body.push(&Statement::Assign(6, Rvalue::StaticPointer(plain)));
    main.body.push(&Statement::Assign(7, Rvalue::StaticPointer(bounds)));
    main.body.push(&load_field(6, 6, link, 0));
    main.body.push(&load_field(4, 6, link, 2));
    main.body.push(&Statement::Assign(8, Rvalue::Operand(c(U64, 0))));
    let mut round = BodyBuf::new();
    round.push(&Statement::Assign(10, Rvalue::Binary(BinaryOp::Eq, U64, l(8), c(U64, 256))));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    round.push_cond(l(10), &mut leave, &mut BodyBuf::new());
    let element = [Projection::Element(l(8))];
    let place = Place { pointer: l(5), ty: array, projections: List::new(&element) };
    round.push(&Statement::Assign(9, Rvalue::Load(place)));
    round.push(&Statement::Assign(11, Rvalue::Cast(U8, U64, l(9))));
    round.push(&add(4, l(4), l(11)));
    round.push(&add(8, l(8), c(U64, 1)));
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut round);
    main.body.push_block(&mut looped);
    let sum = Rvalue::Binary(BinaryOp::Shr(Mode::Wrapping), U64, l(4), c(U64, 4));
    main.body.push(&Statement::Assign(4, sum));
    finish(&mut main.body, 4, 9);
    case.add("main", main);
    let outcome = case.run_as("", &["one", "two"], &[]);
    assert_eq!(outcome.status, (7 + 256 * 9) / 16, "{}\n{}", outcome.stderr, outcome.report);
    assert_eq!(outcome.report.matches("no body for").count(), 2, "{}", outcome.report);
}

#[test]
fn a_broken_static_leaves_the_earlier_ones() {
    let mut case = Case::new("constant_before_a_broken_static");
    let links = Links::new(&mut case);
    let (broken, count) = (case.id("BROKEN"), case.id("COUNT"));
    links.declare(&mut case, "BROKEN", broken, true, 1);
    let initial = Constant::Scalar(U64, 5);
    let found = Static { id: count, terms: List::empty(), ty: U64, initial, writable: true };
    case.declare("COUNT", &Declaration::Static(found));
    let mut main = Fun::new(&[], U8, &[Ty::NonNull, Ty::NonNull, U64, U8]);
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(count)));
    let place = Place { pointer: l(0), ty: U64, projections: List::empty() };
    main.body.push(&Statement::Store(place, c(U64, 40)));
    let mut unused = BodyBuf::new();
    unused.push(&Statement::Assign(1, Rvalue::StaticPointer(broken)));
    main.body.push_cond(c(Ty::Bool, 0), &mut unused, &mut BodyBuf::new());
    main.body.push(&Statement::Assign(1, Rvalue::StaticPointer(count)));
    let place = Place { pointer: l(1), ty: U64, projections: List::empty() };
    main.body.push(&Statement::Assign(2, Rvalue::Load(place)));
    finish(&mut main.body, 2, 3);
    case.add("main", main);
    assert_eq!(case.status(), 40);
}

#[test]
fn statics_that_name_each_other_are_constants() {
    let mut case = Case::new("constant_of_a_circle");
    let known = spots(&mut case);
    let links = Links::new(&mut case);
    let (own, left, right) = (case.id("OWN"), case.id("LEFT"), case.id("RIGHT"));
    links.declare(&mut case, "OWN", own, false, 5);
    links.declare(&mut case, "LEFT", right, false, 20);
    links.declare(&mut case, "RIGHT", left, false, 60);
    let follow_id = case.id("follow");
    let mut follow = Fun::new(&[], U64, &[]);
    let spot = known.ty(&mut follow.terms);
    let link = links.ty(&mut follow.terms);
    follow.params = vec![spot];
    follow.vars = vec![Ty::NonNull, U64, U64];
    follow.body.push(&Statement::Assign(1, Rvalue::Extract(l(0), 1, 0)));
    follow.body.push(&load_field(1, 1, link, 0));
    follow.body.push(&load_field(2, 1, link, 2));
    follow.body.push(&Statement::Assign(3, Rvalue::Extract(l(0), 1, 1)));
    follow.body.push(&add(2, l(2), l(3)));
    follow.body.push(&Statement::Return(l(2)));
    case.add("follow", follow);

    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    main.vars = vec![Ty::NonNull, spot, Ty::NonNull, spot, Ty::NonNull, spot, U64, U64, U8];
    main.body.push(&Statement::Assign(6, Rvalue::Operand(c(U64, 0))));
    for (pointer, id) in [(0, own), (2, left), (4, right)] {
        main.body.push(&Statement::Assign(pointer, Rvalue::StaticPointer(id)));
        main.body.push(&at(pointer + 1, spot, &[l(pointer), c(U64, 1)]));
        main.body.push(&call(7, follow_id, &[l(pointer + 1)]));
        main.body.push(&add(6, l(6), l(7)));
    }
    finish(&mut main.body, 6, 8);
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.status, 5 + 60 + 20 + 3, "{}\n{}", outcome.stderr, outcome.report);
    let text = text_of("constant_of_a_circle", "main");
    assert!(!text.contains(".store"), "{text}");
}

#[test]
fn a_long_function_of_constants_compiles_in_linear_time() {
    let mut case = Case::new("constants_without_end");
    let known = spots(&mut case);
    let mut main = Fun::new(&[], U8, &[]);
    let spot = known.ty(&mut main.terms);
    for number in 0..100_000 {
        let pointer = 2 * number;
        main.vars.extend([Ty::NonNull, spot]);
        main.body.push(&Statement::Assign(pointer, Rvalue::StaticPointer(known.base)));
        main.body.push(&at(pointer + 1, spot, &[l(pointer), c(U64, number as u64)]));
    }
    main.body.push(&Statement::Return(c(U8, 0)));
    let main_id = case.add("main", main);
    let start = Instant::now();
    let output = Compiler::new(&case.program, Options::new()).build(main_id).unwrap();
    assert!(output.wasm.len() > 100_000 * 16);
    assert!(start.elapsed() < Duration::from_secs(60), "{:?}", start.elapsed());
}
