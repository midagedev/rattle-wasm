mod support;

use mir::{
    BinaryOp, BodyBuf, BulkOp, ConstantBuf, Constant, Declaration, FunctionRef, Intrinsic, List,
    Mode, Operand, Place, Projection, Rvalue, Statement, Static, Term, TermBuf, Ty,
};
use support::*;

fn add(target: u32, ty: Ty, a: Operand, b: Operand) -> Statement<'static> {
    Statement::Assign(target, Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), ty, a, b))
}

#[test]
fn builds_and_reads_a_struct() {
    let mut case = Case::new("builds_and_reads_a_struct");
    let pair = case.structure("Pair", &[U8, U64, U16]);
    let mut main = Fun::new(&[], U8, &[]);
    let pair_ty = Ty::Term(main.terms.push(&Term::Named(pair, List::empty())));
    main.vars = vec![pair_ty, U8, U64, U16, pair_ty, U8];
    main.body.push(&Statement::Assign(
        0,
        Rvalue::Construct(pair_ty, 0, List::new(&[c(U8, 7), c(U64, 1000), c(U16, 30)])),
    ));
    main.body.push(&Statement::Assign(4, Rvalue::Operand(l(0))));
    main.body.push(&Statement::Assign(1, Rvalue::Extract(l(4), 0, 0)));
    main.body.push(&Statement::Assign(2, Rvalue::Extract(l(4), 0, 1)));
    main.body.push(&Statement::Assign(3, Rvalue::Extract(l(4), 0, 2)));
    main.body.push(&Statement::Assign(5, Rvalue::TruncatingCast(U64, U8, l(2))));
    main.body.push(&add(1, U8, l(1), l(5)));
    main.body.push(&Statement::Assign(5, Rvalue::TruncatingCast(U16, U8, l(3))));
    main.body.push(&add(1, U8, l(1), l(5)));
    main.body.push(&Statement::Return(l(1)));
    case.add("main", main);
    assert_eq!(case.status(), (7 + (1000 & 0xff) + 30) & 0xff);
}

#[test]
fn copies_structs_of_every_small_size() {
    for count in [9usize, 11, 15, 23, 31, 32, 33, 40] {
        let name = format!("copies_structs_of_every_small_size_{count}");
        let mut case = Case::new(&name);
        let fields = vec![U8; count];
        let wide = case.structure("Wide", &fields);
        let mut main = Fun::new(&[], U8, &[]);
        let wide_ty = Ty::Term(main.terms.push(&Term::Named(wide, List::empty())));
        main.vars = vec![wide_ty, wide_ty, U8, U8];
        let mut first = Vec::new();
        let mut second = Vec::new();
        let mut expected = 0u64;
        for index in 0..count {
            let value = (index as u64 * 7 + 3) % 5;
            let weight = index as u64 % 3 + 1;
            first.push(c(U8, value));
            second.push(c(U8, 4));
            expected += value * weight;
        }
        main.body.push(&Statement::Assign(0, Rvalue::Construct(wide_ty, 0, List::new(&first))));
        main.body.push(&Statement::Assign(1, Rvalue::Operand(l(0))));
        main.body.push(&Statement::Assign(0, Rvalue::Construct(wide_ty, 0, List::new(&second))));
        main.body.push(&Statement::Assign(2, Rvalue::Operand(c(U8, 0))));
        for index in 0..count {
            main.body.push(&Statement::Assign(3, Rvalue::Extract(l(1), 0, index as u32)));
            for _ in 0..index % 3 + 1 {
                main.body.push(&add(2, U8, l(2), l(3)));
            }
        }
        main.body.push(&Statement::Return(l(2)));
        case.add("main", main);
        assert!(expected < 256);
        assert_eq!(case.status() as u64, expected, "{count} bytes");
    }
}

#[test]
fn passes_structs_by_value() {
    let mut case = Case::new("passes_structs_by_value");
    let pair = case.structure("Pair", &[U32, U32]);
    let swap = case.id("swap");

    let mut inner = Fun::new(&[], Ty::Unit, &[]);
    let pair_ty = Ty::Term(inner.terms.push(&Term::Named(pair, List::empty())));
    inner.params = vec![pair_ty, U32];
    inner.result = pair_ty;
    inner.vars = vec![U32, U32];
    inner.body.push(&Statement::Assign(2, Rvalue::Extract(l(0), 0, 0)));
    inner.body.push(&Statement::Assign(3, Rvalue::Extract(l(0), 0, 1)));
    inner.body.push(&add(2, U32, l(2), l(1)));
    inner.body.push(&Statement::Assign(
        0,
        Rvalue::Construct(pair_ty, 0, List::new(&[l(3), l(2)])),
    ));
    inner.body.push(&Statement::Return(l(0)));
    case.add("swap", inner);

    let mut main = Fun::new(&[], U8, &[]);
    let pair_ty = Ty::Term(main.terms.push(&Term::Named(pair, List::empty())));
    main.vars = vec![pair_ty, pair_ty, U32, U32, U8];
    main.body.push(&Statement::Assign(
        0,
        Rvalue::Construct(pair_ty, 0, List::new(&[c(U32, 3), c(U32, 40)])),
    ));
    main.body.push(&Statement::Call(
        1,
        FunctionRef::Function(swap, List::empty()),
        List::new(&[l(0), c(U32, 100)]),
    ));
    main.body.push(&Statement::Assign(2, Rvalue::Extract(l(1), 0, 0)));
    main.body.push(&Statement::Assign(3, Rvalue::Extract(l(0), 0, 0)));
    main.body.push(&add(2, U32, l(2), l(3)));
    main.body.push(&Statement::Assign(3, Rvalue::Extract(l(1), 0, 1)));
    main.body.push(&add(2, U32, l(2), l(3)));
    main.body.push(&Statement::Assign(4, Rvalue::TruncatingCast(U32, U8, l(2))));
    main.body.push(&Statement::Return(l(4)));
    case.add("main", main);
    assert_eq!(case.status(), 40 + 3 + 103);
}

#[test]
fn tells_variants_apart() {
    let mut case = Case::new("tells_variants_apart");
    let shape = case.enumeration("Shape", &[&[], &[U32], &[U8, U8]]);
    let mut main = Fun::new(&[], U8, &[]);
    let shape_ty = Ty::Term(main.terms.push(&Term::Named(shape, List::empty())));
    main.vars = vec![shape_ty, U32, U8, U8, U32];
    main.body.push(&Statement::Assign(
        0,
        Rvalue::Construct(shape_ty, 2, List::new(&[c(U8, 20), c(U8, 9)])),
    ));
    main.body.push(&Statement::Assign(1, Rvalue::VariantOf(l(0))));
    main.body.push(&Statement::Assign(2, Rvalue::Extract(l(0), 2, 1)));
    main.body.push(&Statement::Assign(3, Rvalue::TruncatingCast(U32, U8, l(1))));
    main.body.push(&add(2, U8, l(2), l(3)));
    main.body.push(&Statement::Assign(
        0,
        Rvalue::Construct(shape_ty, 1, List::new(&[c(U32, 100)])),
    ));
    main.body.push(&Statement::Assign(1, Rvalue::VariantOf(l(0))));
    main.body.push(&Statement::Assign(4, Rvalue::Extract(l(0), 1, 0)));
    main.body.push(&add(1, U32, l(1), l(4)));
    main.body.push(&Statement::Assign(3, Rvalue::TruncatingCast(U32, U8, l(1))));
    main.body.push(&add(2, U8, l(2), l(3)));
    main.body.push(&Statement::Return(l(2)));
    case.add("main", main);
    assert_eq!(case.status(), 9 + 2 + 1 + 100);
}

#[test]
fn stores_and_loads_through_places() {
    let mut case = Case::new("stores_and_loads_through_places");
    let pair = case.structure("Pair", &[U8, U32]);
    let mut main = Fun::new(&[], U8, &[]);
    let pair_ty = Ty::Term(main.terms.push(&Term::Named(pair, List::empty())));
    let row = Ty::Term(main.terms.push(&Term::FixedArray(pair_ty, 4)));
    main.vars = vec![Ty::RawPointer, U32, U8, Ty::RawPointer, U64, U32];
    let mut inner = BodyBuf::new();
    inner.push(&Statement::Assign(4, Rvalue::Operand(c(U64, 0))));
    let mut filling = BodyBuf::new();
    filling.push(&Statement::Assign(5, Rvalue::TruncatingCast(U64, U32, l(4))));
    filling.push(&Statement::Store(
        Place {
            pointer: l(0),
            ty: row,
            projections: List::new(&[Projection::Element(l(4)), Projection::Field(0, 1)]),
        },
        l(5),
    ));
    filling.push(&add(4, U64, l(4), c(U64, 1)));
    filling.push(&Statement::Assign(
        2,
        Rvalue::Binary(BinaryOp::Ge, U64, l(4), c(U64, 4)),
    ));
    let mut leave = BodyBuf::new();
    leave.push(&Statement::Exit(1));
    let mut stay = BodyBuf::new();
    filling.push_cond(l(2), &mut leave, &mut stay);
    let mut looped = BodyBuf::new();
    looped.push_loop(&mut filling);
    inner.push_block(&mut looped);
    inner.push(&Statement::Assign(
        3,
        Rvalue::AddressOf(Place {
            pointer: l(0),
            ty: row,
            projections: List::new(&[Projection::Element(c(U64, 1))]),
        }),
    ));
    inner.push(&Statement::Assign(
        1,
        Rvalue::Load(Place {
            pointer: l(3),
            ty: pair_ty,
            projections: List::new(&[
                Projection::Further(c(I64, 2)),
                Projection::Field(0, 1),
            ]),
        }),
    ));
    inner.push(&Statement::Store(
        Place {
            pointer: l(3),
            ty: pair_ty,
            projections: List::new(&[Projection::Field(0, 0)]),
        },
        c(U8, 40),
    ));
    inner.push(&Statement::Assign(
        2,
        Rvalue::Load(Place {
            pointer: l(0),
            ty: row,
            projections: List::new(&[Projection::Element(c(U64, 1)), Projection::Field(0, 0)]),
        }),
    ));
    main.body.push_storage(0, row, &mut inner);
    main.body.push(&Statement::Assign(5, Rvalue::Cast(U8, U32, l(2))));
    main.body.push(&add(1, U32, l(1), l(5)));
    main.body.push(&Statement::Assign(2, Rvalue::TruncatingCast(U32, U8, l(1))));
    main.body.push(&Statement::Return(l(2)));
    case.add("main", main);
    assert_eq!(case.status(), 43);
}

#[test]
fn writes_a_static_to_standard_output() {
    let mut case = Case::new("writes_a_static");
    let text = b"hello from a static\n";
    let mut terms = TermBuf::new();
    let bytes_ty = Ty::Term(terms.push(&Term::FixedArray(U8, text.len() as u64)));
    let mut fields = ConstantBuf::new();
    for byte in text {
        fields.push(&Constant::Scalar(U8, *byte as u128));
    }
    let mut whole = ConstantBuf::new();
    whole.push_aggregate(bytes_ty, 0, &mut fields);
    let greeting = case.id("GREETING");
    let initial = whole.as_constants().next().unwrap();
    case.declare(
        "GREETING",
        &Declaration::Static(Static {
            id: greeting,
            terms: terms.as_list(),
            ty: bytes_ty,
            initial,
            writable: false,
        }),
    );
    let counter = case.id("COUNTER");
    case.declare(
        "COUNTER",
        &Declaration::Static(Static {
            id: counter,
            terms: List::empty(),
            ty: U32,
            initial: Constant::Scalar(U32, 5),
            writable: true,
        }),
    );

    let mut main = Fun::new(&[], U8, &[Ty::RawPointer, I64, Ty::RawPointer, U32, U8]);
    main.body.push(&Statement::Assign(0, Rvalue::StaticPointer(greeting)));
    main.body.push(&Statement::Assign(
        1,
        Rvalue::Intrinsic(
            Intrinsic::SystemCall(mir::SystemCall::new(b"write")),
            List::new(&[c(U32, 1), l(0), c(U64, text.len() as u64)]),
        ),
    ));
    main.body.push(&Statement::Assign(2, Rvalue::StaticPointer(counter)));
    main.body.push(&Statement::Assign(
        3,
        Rvalue::Load(Place {
            pointer: l(2),
            ty: U32,
            projections: List::empty(),
        }),
    ));
    main.body.push(&add(3, U32, l(3), c(U32, 1)));
    main.body.push(&Statement::Store(
        Place {
            pointer: l(2),
            ty: U32,
            projections: List::empty(),
        },
        l(3),
    ));
    main.body.push(&Statement::Assign(
        3,
        Rvalue::Load(Place {
            pointer: l(2),
            ty: U32,
            projections: List::empty(),
        }),
    ));
    main.body.push(&Statement::Assign(4, Rvalue::TruncatingCast(I64, U8, l(1))));
    main.body.push(&Statement::Assign(
        4,
        Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), U8, l(4), c(U8, 0)),
    ));
    main.body.push(&Statement::Assign(4, Rvalue::TruncatingCast(U32, U8, l(3))));
    main.body.push(&Statement::Return(l(4)));
    case.add("main", main);
    let outcome = case.run();
    assert_eq!(outcome.stdout, "hello from a static\n", "{}", outcome.stderr);
    assert_eq!(outcome.status, 6);
    assert!(outcome.report.contains("sys.write (3 arguments)"));
}

#[test]
fn copies_fills_and_compares_bytes() {
    let mut case = Case::new("copies_fills_and_compares");
    let mut main = Fun::new(&[], U8, &[]);
    let block = Ty::Term(main.terms.push(&Term::FixedArray(U8, 16)));
    main.vars = vec![Ty::RawPointer, Ty::RawPointer, Ty::Unit, I8, U8, I8];
    let mut inner = BodyBuf::new();
    let mut innermost = BodyBuf::new();
    innermost.push(&Statement::Bulk(
        2,
        BulkOp::FillBytes,
        List::new(&[l(0), c(U8, 0x41), c(U64, 16)]),
    ));
    innermost.push(&Statement::Bulk(
        2,
        BulkOp::FillBytes,
        List::new(&[l(1), c(U8, 0x42), c(U64, 16)]),
    ));
    innermost.push(&Statement::Bulk(
        3,
        BulkOp::CompareBytes,
        List::new(&[l(0), l(1), c(U64, 16)]),
    ));
    innermost.push(&Statement::Bulk(
        2,
        BulkOp::CopyNonoverlapping,
        List::new(&[l(0), l(1), c(U64, 8)]),
    ));
    innermost.push(&Statement::Bulk(
        5,
        BulkOp::CompareBytes,
        List::new(&[l(1), l(0), c(U64, 16)]),
    ));
    innermost.push(&Statement::Assign(
        3,
        Rvalue::Binary(BinaryOp::Sub(Mode::Wrapping), I8, l(5), l(3)),
    ));
    innermost.push(&Statement::Assign(
        4,
        Rvalue::Load(Place {
            pointer: l(0),
            ty: block,
            projections: List::new(&[Projection::Element(c(U64, 7))]),
        }),
    ));
    inner.push_storage(1, block, &mut innermost);
    main.body.push_storage(0, block, &mut inner);
    main.body.push(&Statement::Assign(5, Rvalue::TruncatingCast(U8, I8, l(4))));
    main.body.push(&Statement::Assign(
        3,
        Rvalue::Binary(BinaryOp::Add(Mode::Wrapping), I8, l(5), l(3)),
    ));
    main.body.push(&Statement::Assign(4, Rvalue::TruncatingCast(I8, U8, l(3))));
    main.body.push(&Statement::Return(l(4)));
    case.add("main", main);
    assert_eq!(case.status(), 0x42 + 2);
}

#[test]
fn maps_pages_and_keeps_what_is_stored() {
    let mut case = Case::new("maps_pages");
    let mut main = Fun::new(
        &[],
        U8,
        &[Ty::RawPointer, Ty::RawPointer, U64, U64, Ty::Unit, Ty::RawPointer, U8, U64],
    );
    let size = 3 * 1024 * 1024;
    main.body.push(&Statement::Assign(
        0,
        Rvalue::Intrinsic(Intrinsic::MapPages, List::new(&[c(U64, size)])),
    ));
    main.body.push(&Statement::Assign(
        1,
        Rvalue::Intrinsic(Intrinsic::Offset, List::new(&[l(0), c(I64, size - 8)])),
    ));
    main.body.push(&Statement::Assign(
        2,
        Rvalue::Load(Place {
            pointer: l(1),
            ty: U64,
            projections: List::empty(),
        }),
    ));
    main.body.push(&Statement::Store(
        Place {
            pointer: l(1),
            ty: U64,
            projections: List::empty(),
        },
        c(U64, 77),
    ));
    main.body.push(&Statement::Assign(
        5,
        Rvalue::Intrinsic(
            Intrinsic::RemapPages,
            List::new(&[l(0), c(U64, size), c(U64, 2 * size)]),
        ),
    ));
    main.body.push(&Statement::Assign(
        1,
        Rvalue::Intrinsic(Intrinsic::Offset, List::new(&[l(5), c(I64, size - 8)])),
    ));
    main.body.push(&Statement::Assign(
        3,
        Rvalue::Load(Place {
            pointer: l(1),
            ty: U64,
            projections: List::empty(),
        }),
    ));
    main.body.push(&Statement::Assign(
        7,
        Rvalue::Intrinsic(Intrinsic::Addr, List::new(&[l(5)])),
    ));
    main.body.push(&Statement::Assign(
        7,
        Rvalue::Binary(BinaryOp::BitAnd, U64, l(7), c(U64, 0x1f_ffff)),
    ));
    main.body.push(&add(3, U64, l(3), l(2)));
    main.body.push(&add(3, U64, l(3), l(7)));
    main.body.push(&Statement::Assign(
        4,
        Rvalue::Intrinsic(Intrinsic::UnmapPages, List::new(&[l(5), c(U64, 2 * size)])),
    ));
    main.body.push(&Statement::Assign(6, Rvalue::TruncatingCast(U64, U8, l(3))));
    main.body.push(&Statement::Return(l(6)));
    case.add("main", main);
    assert_eq!(case.status(), 77);
}

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const FILLED: u64 = 0xa5a5_a5a5_a5a5_a5a5;

struct Pages {
    fun: Fun,
    checks: u64,
}

impl Pages {
    fn new() -> Pages {
        Pages {
            fun: Fun::new(&[], U8, &[]),
            checks: 0,
        }
    }

    fn local(&mut self, ty: Ty) -> u32 {
        self.fun.vars.push(ty);
        self.fun.vars.len() as u32 - 1
    }

    fn assign(&mut self, ty: Ty, value: Rvalue<'_>) -> u32 {
        let target = self.local(ty);
        self.fun.body.push(&Statement::Assign(target, value));
        target
    }

    fn intrinsic(&mut self, ty: Ty, name: Intrinsic<'static>, operands: &[Operand]) -> u32 {
        self.assign(ty, Rvalue::Intrinsic(name, List::new(operands)))
    }

    fn map(&mut self, size: u64) -> u32 {
        self.intrinsic(Ty::RawPointer, Intrinsic::MapPages, &[c(U64, size)])
    }

    fn unmap(&mut self, pointer: u32, size: u64) {
        self.intrinsic(Ty::Unit, Intrinsic::UnmapPages, &[l(pointer), c(U64, size)]);
    }

    fn remap(&mut self, pointer: u32, size: u64, new_size: u64) -> u32 {
        let operands = [l(pointer), c(U64, size), c(U64, new_size)];
        self.intrinsic(Ty::RawPointer, Intrinsic::RemapPages, &operands)
    }

    fn at(&mut self, pointer: u32, offset: u64) -> u32 {
        self.intrinsic(Ty::RawPointer, Intrinsic::Offset, &[l(pointer), c(I64, offset)])
    }

    fn fill(&mut self, pointer: u32, size: u64) {
        let target = self.local(Ty::Unit);
        self.fun.body.push(&Statement::Bulk(
            target,
            BulkOp::FillBytes,
            List::new(&[l(pointer), c(U8, 0xa5), c(U64, size)]),
        ));
    }

    fn check(&mut self, left: Operand, right: Operand) {
        self.checks += 1;
        let equal = self.assign(Ty::Bool, Rvalue::Binary(BinaryOp::Eq, U64, left, right));
        let mut fine = BodyBuf::new();
        let mut wrong = BodyBuf::new();
        wrong.push(&Statement::Return(c(U8, self.checks)));
        self.fun.body.push_cond(l(equal), &mut fine, &mut wrong);
    }

    fn check_filled(&mut self, pointer: u32, offset: u64) {
        let pointer = self.at(pointer, offset);
        let value = self.assign(U64, Rvalue::Load(word(pointer)));
        self.check(l(value), c(U64, FILLED));
    }

    fn check_null(&mut self, pointer: u32) {
        let address = self.intrinsic(U64, Intrinsic::Addr, &[l(pointer)]);
        self.check(l(address), c(U64, 0));
    }

    fn check_distance(&mut self, from: u32, to: u32, distance: u64) {
        let from = self.intrinsic(U64, Intrinsic::Addr, &[l(from)]);
        let to = self.intrinsic(U64, Intrinsic::Addr, &[l(to)]);
        let between = Rvalue::Binary(BinaryOp::Sub(Mode::Wrapping), U64, l(to), l(from));
        let between = self.assign(U64, between);
        self.check(l(between), c(U64, distance));
    }

    fn check_zero(&mut self, pointer: u32, size: u64) {
        let seen = self.assign(U64, Rvalue::Operand(c(U64, 0)));
        let offset = self.assign(I64, Rvalue::Operand(c(I64, 0)));
        let place = self.local(Ty::RawPointer);
        let value = self.local(U64);
        let done = self.local(Ty::Bool);
        let mut inner = BodyBuf::new();
        inner.push(&Statement::Assign(
            place,
            Rvalue::Intrinsic(Intrinsic::Offset, List::new(&[l(pointer), l(offset)])),
        ));
        inner.push(&Statement::Assign(value, Rvalue::Load(word(place))));
        inner.push(&Statement::Assign(seen, Rvalue::Binary(BinaryOp::BitOr, U64, l(seen), l(value))));
        inner.push(&add(offset, I64, l(offset), c(I64, 8)));
        inner.push(&Statement::Assign(done, Rvalue::Binary(BinaryOp::Ge, I64, l(offset), c(I64, size))));
        self.repeat(done, inner);
        self.check(l(seen), c(U64, 0));
    }

    fn repeat(&mut self, done: u32, mut inner: BodyBuf) {
        let mut leave = BodyBuf::new();
        leave.push(&Statement::Exit(1));
        let mut stay = BodyBuf::new();
        inner.push_cond(l(done), &mut leave, &mut stay);
        let mut looped = BodyBuf::new();
        looped.push_loop(&mut inner);
        self.fun.body.push_block(&mut looped);
    }

    fn first_wrong_check(self, name: &str) -> i32 {
        self.first_wrong_check_within(name, None)
    }

    fn first_wrong_check_within(mut self, name: &str, most_pages: Option<u32>) -> i32 {
        self.fun.body.push(&Statement::Return(c(U8, 0)));
        let mut case = Case::new(name);
        case.most_pages = most_pages;
        case.add("main", self.fun);
        case.status()
    }
}

fn word(pointer: u32) -> Place<'static> {
    Place {
        pointer: l(pointer),
        ty: U64,
        projections: List::empty(),
    }
}

#[test]
fn maps_a_freed_block_again_and_clears_it() {
    let mut pages = Pages::new();
    let size = 3 * MIB;
    let first = pages.map(size);
    let middle = pages.map(size);
    let last = pages.map(size);
    pages.fill(first, size);
    pages.fill(middle, size);
    pages.fill(last, size);
    pages.unmap(middle, size);
    let again = pages.map(size);
    pages.check_distance(middle, again, 0);
    pages.check_zero(again, size);
    pages.check_filled(first, size - 8);
    pages.check_filled(last, 0);
    assert_eq!(pages.first_wrong_check("maps_a_freed_block_again"), 0);
}

#[test]
fn maps_and_unmaps_a_thousand_times_in_bounded_memory() {
    let mut pages = Pages::new();
    let before = pages.map(MIB);
    let first = pages.local(Ty::RawPointer);
    let second = pages.local(Ty::RawPointer);
    let nothing = pages.local(Ty::Unit);
    let done = pages.local(Ty::Bool);
    let count = pages.assign(U64, Rvalue::Operand(c(U64, 0)));
    let mut inner = BodyBuf::new();
    for target in [first, second] {
        inner.push(&Statement::Assign(
            target,
            Rvalue::Intrinsic(Intrinsic::MapPages, List::new(&[c(U64, MIB)])),
        ));
    }
    for target in [first, second] {
        inner.push(&Statement::Assign(
            nothing,
            Rvalue::Intrinsic(Intrinsic::UnmapPages, List::new(&[l(target), c(U64, MIB)])),
        ));
    }
    inner.push(&add(count, U64, l(count), c(U64, 1)));
    inner.push(&Statement::Assign(done, Rvalue::Binary(BinaryOp::Ge, U64, l(count), c(U64, 1000))));
    pages.repeat(done, inner);
    let after = pages.map(MIB);
    pages.check_distance(before, after, 2 * MIB);
    assert_eq!(pages.first_wrong_check("maps_and_unmaps_a_thousand_times"), 0);
}

#[test]
fn joins_free_neighbours_in_any_order() {
    for order in [[0usize, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let mut pages = Pages::new();
        let sizes = [MIB, 2 * MIB, MIB];
        let blocks = [pages.map(sizes[0]), pages.map(sizes[1]), pages.map(sizes[2])];
        pages.map(MIB);
        for index in 0..3 {
            pages.fill(blocks[index], sizes[index]);
        }
        for index in order {
            pages.unmap(blocks[index], sizes[index]);
        }
        let whole = pages.map(6 * MIB);
        pages.check_distance(blocks[0], whole, 0);
        pages.check_zero(whole, 6 * MIB);
        let name = format!("joins_free_neighbours_{}{}{}", order[0], order[1], order[2]);
        assert_eq!(pages.first_wrong_check(&name), 0, "{order:?}");
    }
}

#[test]
fn splits_a_free_block() {
    let mut pages = Pages::new();
    let block = pages.map(8 * MIB);
    let fence = pages.map(MIB);
    pages.fill(block, 8 * MIB);
    pages.unmap(block, 8 * MIB);
    let first = pages.map(MIB);
    pages.check_distance(block, first, 0);
    pages.fill(first, MIB);
    let second = pages.map(4 * MIB);
    pages.check_distance(block, second, 2 * MIB);
    pages.check_zero(second, 4 * MIB);
    let large = pages.map(3 * MIB);
    pages.check_distance(fence, large, 2 * MIB);
    let third = pages.map(2 * MIB);
    pages.check_distance(block, third, 6 * MIB);
    pages.check_zero(third, 2 * MIB);
    pages.check_filled(first, MIB - 8);
    assert_eq!(pages.first_wrong_check("splits_a_free_block"), 0);
}

#[test]
fn aligns_a_block_inside_a_free_one() {
    let mut pages = Pages::new();
    let block = pages.map(8 * MIB);
    pages.map(MIB);
    pages.fill(block, 8 * MIB);
    let inside = pages.at(block, 4096);
    pages.unmap(inside, 5 * MIB);
    let aligned = pages.map(3 * MIB);
    pages.check_distance(block, aligned, 2 * MIB);
    pages.check_zero(aligned, 3 * MIB);
    pages.check_filled(block, 4088);
    pages.check_filled(block, 5 * MIB + 4096);
    assert_eq!(pages.first_wrong_check("aligns_a_block_inside"), 0);
}

#[test]
fn keeps_the_pages_around_an_unmapped_one() {
    let mut pages = Pages::new();
    let block = pages.map(10240);
    pages.fill(block, 10240);
    let hole = pages.at(block, 4096);
    pages.unmap(hole, 4096);
    pages.check_filled(block, 4088);
    pages.check_filled(block, 8192);
    assert_eq!(pages.first_wrong_check("keeps_the_pages_around"), 0);
}

#[test]
fn gives_back_every_free_block_at_the_end() {
    let mut pages = Pages::new();
    let first = pages.map(MIB);
    let second = pages.map(3 * MIB);
    pages.fill(first, MIB);
    pages.fill(second, 3 * MIB);
    pages.unmap(first, MIB);
    pages.unmap(second, 3 * MIB);
    let whole = pages.map(16 * MIB);
    pages.check_distance(first, whole, 0);
    pages.check_zero(whole, 16 * MIB);
    assert_eq!(pages.first_wrong_check("gives_back_every_free_block"), 0);
}

#[test]
fn remaps_into_a_free_block_and_frees_the_old_one() {
    let mut pages = Pages::new();
    let free = pages.map(4 * MIB);
    let old = pages.map(MIB);
    pages.map(MIB);
    pages.fill(free, 4 * MIB);
    pages.fill(old, MIB);
    pages.unmap(free, 4 * MIB);
    let new = pages.remap(old, MIB, 3 * MIB);
    pages.check_distance(free, new, 0);
    pages.check_filled(new, MIB - 8);
    let rest = pages.at(new, MIB);
    pages.check_zero(rest, 2 * MIB);
    let again = pages.map(MIB);
    pages.check_distance(old, again, 0);
    pages.check_zero(again, MIB);
    assert_eq!(pages.first_wrong_check("remaps_into_a_free_block"), 0);
}

#[test]
fn keeps_the_list_whole_when_a_block_fits_exactly() {
    let mut pages = Pages::new();
    let size = 2 * MIB;
    pages.map(size);
    let first = pages.map(size);
    let fence = pages.map(size);
    let second = pages.map(size);
    let last = pages.map(MIB);
    pages.fill(fence, size);
    pages.fill(last, MIB);
    pages.unmap(first, size);
    pages.unmap(second, size);
    let longer = pages.map(size + 4096);
    pages.check_distance(last, longer, size);
    let again = pages.map(size);
    pages.check_distance(first, again, 0);
    pages.check_filled(fence, 0);
    let other = pages.map(size);
    pages.check_distance(second, other, 0);
    pages.check_filled(last, 0);
    assert_eq!(pages.first_wrong_check("keeps_the_list_whole"), 0);
}

#[test]
fn keeps_the_part_before_an_aligned_block() {
    let mut pages = Pages::new();
    let block = pages.map(8 * MIB);
    pages.map(MIB);
    let inside = pages.at(block, 4096);
    pages.unmap(inside, 5 * MIB);
    let aligned = pages.map(3 * MIB);
    pages.check_distance(block, aligned, 2 * MIB);
    pages.unmap(aligned, 3 * MIB);
    pages.unmap(block, 4096);
    let whole = pages.map(5 * MIB);
    pages.check_distance(block, whole, 0);
    assert_eq!(pages.first_wrong_check("keeps_the_part_before"), 0);
}

#[test]
fn keeps_the_page_after_a_hole() {
    let mut pages = Pages::new();
    let block = pages.map(4 * MIB);
    pages.fill(block, 4 * MIB);
    let hole = pages.at(block, 2 * MIB);
    pages.unmap(hole, 4096);
    pages.map(8192);
    let again = pages.map(4096);
    pages.check_distance(block, again, 2 * MIB);
    pages.check_filled(block, 2 * MIB - 8);
    pages.check_filled(block, 2 * MIB + 4096);
    assert_eq!(pages.first_wrong_check("keeps_the_page_after_a_hole"), 0);
}

#[test]
fn leaves_what_it_gives_back_at_the_end_as_it_was() {
    let mut pages = Pages::new();
    let block = pages.map(MIB);
    pages.fill(block, MIB);
    pages.unmap(block, MIB);
    pages.check_filled(block, 4096);
    pages.check_filled(block, MIB - 8);
    assert_eq!(pages.first_wrong_check("leaves_what_it_gives_back"), 0);
}

#[test]
fn clears_all_that_was_ever_mapped_at_the_end() {
    let mut pages = Pages::new();
    let large = pages.map(4 * MIB);
    pages.fill(large, 4 * MIB);
    pages.unmap(large, 4 * MIB);
    let small = pages.map(MIB);
    pages.check_distance(large, small, 0);
    pages.check_zero(small, MIB);
    let after = pages.map(3 * MIB);
    pages.check_distance(large, after, 2 * MIB);
    pages.check_zero(after, 3 * MIB);
    assert_eq!(pages.first_wrong_check("clears_all_that_was_ever_mapped"), 0);
}

#[test]
fn refuses_a_block_that_is_too_large() {
    let mut pages = Pages::new();
    let free = pages.map(8 * MIB);
    pages.map(MIB);
    pages.unmap(free, 8 * MIB);
    for size in [0, GIB + 1, 0u64.wrapping_sub(2 * MIB), u64::MAX] {
        let refused = pages.map(size);
        pages.check_null(refused);
    }
    let again = pages.map(8 * MIB);
    pages.check_distance(free, again, 0);
    assert_eq!(pages.first_wrong_check("refuses_a_block_that_is_too_large"), 0);
}

#[test]
fn refuses_a_block_that_ends_at_four_gibibytes() {
    let mut pages = Pages::new();
    pages.map(GIB);
    pages.map(GIB);
    let last = pages.map(GIB);
    let last = pages.intrinsic(U64, Intrinsic::Addr, &[l(last)]);
    let left = Rvalue::Binary(BinaryOp::Sub(Mode::Wrapping), U64, c(U64, 3 * GIB), l(last));
    let left = pages.assign(U64, left);
    let refused = pages.intrinsic(Ty::RawPointer, Intrinsic::MapPages, &[l(left)]);
    pages.check_null(refused);
    assert_eq!(pages.first_wrong_check("refuses_a_block_that_ends_at"), 0);
}

#[test]
fn changes_nothing_when_memory_cannot_grow() {
    let mut pages = Pages::new();
    let block = pages.map(4 * MIB);
    pages.fill(block, 4 * MIB);
    pages.unmap(block, 4 * MIB);
    let refused = pages.map(64 * MIB);
    pages.check_null(refused);
    let again = pages.map(4 * MIB);
    pages.check_distance(block, again, 0);
    pages.check_zero(again, 4 * MIB);
    let name = "changes_nothing_when_memory_cannot_grow";
    assert_eq!(pages.first_wrong_check_within(name, Some(512)), 0);
}

#[test]
fn keeps_a_block_when_no_bytes_are_unmapped() {
    let mut pages = Pages::new();
    let block = pages.map(MIB);
    pages.fill(block, MIB);
    let inside = pages.at(block, 4096);
    pages.unmap(inside, 0);
    pages.check_filled(inside, 0);
    assert_eq!(pages.first_wrong_check("keeps_a_block_when_no_bytes"), 0);
}

#[test]
fn remaps_to_a_shorter_block() {
    let mut pages = Pages::new();
    let free = pages.map(MIB);
    let fence = pages.map(MIB);
    let old = pages.map(3 * MIB);
    pages.map(MIB);
    pages.fill(old, 3 * MIB);
    pages.unmap(free, MIB);
    let new = pages.remap(old, 3 * MIB, MIB);
    pages.check_distance(free, new, 0);
    pages.check_filled(new, MIB - 8);
    pages.check_zero(fence, MIB);
    assert_eq!(pages.first_wrong_check("remaps_to_a_shorter_block"), 0);
}

#[test]
fn keeps_a_block_that_it_cannot_remap() {
    let mut pages = Pages::new();
    let old = pages.map(4096);
    pages.map(MIB);
    pages.fill(old, 4096);
    let refused = pages.remap(old, 4096, GIB + 1);
    pages.check_null(refused);
    let next = pages.map(4096);
    pages.check_distance(old, next, 4 * MIB);
    pages.check_filled(old, 0);
    pages.check_filled(old, 4088);
    assert_eq!(pages.first_wrong_check("keeps_a_block_that_it_cannot_remap"), 0);
}
