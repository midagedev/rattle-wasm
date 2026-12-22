use crate::casts::CastKind;
use crate::classes::{Class, is_wide, scalar_class};
use crate::compiler::{
    Addr, Compiler, Key, Lower, SHAPE_FUSED, SHAPE_FUSED_SINGLE, Slot, no,
};
use crate::parts::Part;
use crate::wasm::code::{ValType, op};
use base::ItemId;
use layout::{Concrete, View};
use mir::{
    BinaryOp, BulkOp, Declaration, GenericArg, ImplConstant, List, Local, Operand, Rvalue, Ty,
    UnaryOp,
};

fn is_comparison(operator: BinaryOp) -> bool {
    matches!(
        operator,
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
    )
}

impl<'p> Compiler<'p> {
    pub fn finish(&mut self, target: Local, produced: Class) -> Lower<()> {
        let slot = self.slot(target)?;
        if slot.class == produced {
            return self.store_local(target);
        }
        match (produced, slot.class) {
            (Class::I64, Class::I32) => self.f.code.op(op::I32_WRAP_I64),
            (Class::I32, Class::I64) => self.f.code.op(op::I64_EXTEND_I32_U),
            (Class::Zero, Class::Zero) => return Ok(()),
            (_, Class::Zero) => {
                self.f.code.drop_();
                return Ok(());
            }
            _ => return no("a value has another class than its local"),
        }
        self.store_local(target)
    }

    fn target_addr(&self, slot: Slot) -> Lower<Addr> {
        match slot.class {
            Class::Memory => Ok(Addr::Frame(slot.index)),
            Class::Zero => Ok(Addr::Frame(0)),
            _ => no("a value in memory is assigned to a scalar"),
        }
    }

    pub fn assign(&mut self, target: Local, rvalue: &Rvalue<'_>) -> Lower<()> {
        self.count_rvalue(rvalue);
        if self.fixed(target) != 0 {
            return Ok(());
        }
        let slot = self.slot(target)?;
        match rvalue {
            Rvalue::Operand(source) => self.assign_operand(slot, target, *source),
            Rvalue::Unary(operator, ty, source) => {
                let scalar = self.scalar_of_ty(*ty)?;
                if is_wide(scalar) {
                    return self.wide_unary(*operator, scalar, *source, slot, target);
                }
                self.unary(*operator, scalar, *source)?;
                let produced = match operator {
                    UnaryOp::IsNan => Class::I32,
                    _ => scalar_class(scalar),
                };
                self.finish(target, produced)
            }
            Rvalue::Binary(operator, ty, left, right) => {
                let scalar = self.scalar_of_ty(*ty)?;
                if is_wide(scalar) {
                    return self.wide_binary(*operator, scalar, *left, *right, slot, target);
                }
                self.binary(*operator, scalar, *left, *right)?;
                let produced = if is_comparison(*operator) || *operator == BinaryOp::ThreeWay {
                    Class::I32
                } else {
                    scalar_class(scalar)
                };
                self.finish(target, produced)
            }
            Rvalue::MulAdd(_, ty, a, b, c) => {
                let scalar = self.scalar_of_ty(*ty)?;
                let class = scalar_class(scalar);
                let import = match class {
                    Class::F32 => self.import("fused_single", 3, SHAPE_FUSED_SINGLE),
                    Class::F64 => self.import("fused", 3, SHAPE_FUSED),
                    _ => return no("a multiply-add of values that are not floats"),
                };
                self.push_class(*a, class)?;
                self.push_class(*b, class)?;
                self.push_class(*c, class)?;
                match import {
                    Some(number) => self.f.code.call(number),
                    None => {
                        self.f.code.unreachable();
                        self.f.code.op(op::DROP);
                        self.f.code.op(op::DROP);
                    }
                }
                self.finish(target, class)
            }
            Rvalue::Cast(from, to, source) => {
                self.assign_cast(CastKind::Exact, *from, *to, *source, slot, target)
            }
            Rvalue::TruncatingCast(from, to, source) => {
                self.assign_cast(CastKind::Truncating, *from, *to, *source, slot, target)
            }
            Rvalue::SaturatingCast(from, to, source) => {
                self.assign_cast(CastKind::Saturating, *from, *to, *source, slot, target)
            }
            Rvalue::BitCast(from, to, source) => {
                self.assign_cast(CastKind::Bits, *from, *to, *source, slot, target)
            }
            Rvalue::RoundingCast(_, from, to, source) => {
                self.assign_cast(CastKind::Rounding, *from, *to, *source, slot, target)
            }
            Rvalue::ChooseBits(_, source) => {
                let class = self.push(*source)?;
                self.finish(target, class)
            }
            Rvalue::Construct(ty, variant, sources) => {
                let concrete = self.resolve(*ty)?;
                let info = self.info(concrete)?;
                if info.class == Class::Zero {
                    return Ok(());
                }
                match self.parts(slot) {
                    Some(parts) => return self.construct_parts(concrete, *variant, sources, &parts),
                    None => {}
                }
                let to = self.target_addr(slot)?;
                let mut index: u64 = 0;
                for source in sources.clone() {
                    let (offset, _) = self.field(concrete, *variant, index)?;
                    let at = self.offset(to, offset as u32);
                    self.move_operand(at, source)?;
                    index += 1;
                }
                self.write_tag(to, concrete, *variant)
            }
            Rvalue::Extract(source, variant, index) => {
                let ty = self.operand_type(*source)?;
                let (offset, field) = self.field(ty, *variant, *index as u64)?;
                let info = self.info(field)?;
                if info.class == Class::Zero {
                    return Ok(());
                }
                match self.operand_parts(*source) {
                    Some(parts) => return self.extract_part(&parts, offset as u32, field, slot, target),
                    None => {}
                }
                let from = self.address(*source)?;
                let at = self.offset(from, offset as u32);
                self.fetch_into(at, field, slot, target)
            }
            Rvalue::VariantOf(source) => {
                let ty = self.operand_type(*source)?;
                let from = self.address(*source)?;
                self.variant(from, ty)?;
                self.finish(target, Class::I32)
            }
            Rvalue::Load(place) => {
                let (from, ty) = self.place(place)?;
                self.fetch_into(from, ty, slot, target)
            }
            Rvalue::AddressOf(place) => {
                self.place_address(place)?;
                self.finish(target, Class::I64)
            }
            Rvalue::VariantAt(place) => {
                let (from, ty) = self.place(place)?;
                self.variant(from, ty)?;
                self.finish(target, Class::I32)
            }
            Rvalue::SizeOf(ty) => {
                let concrete = self.resolve(*ty)?;
                let size = self.info(concrete)?.size;
                self.f.code.i64_const(size as i64);
                self.finish(target, Class::I64)
            }
            Rvalue::AlignOf(ty) => {
                let concrete = self.resolve(*ty)?;
                let align = self.info(concrete)?.align;
                self.f.code.i64_const(align as i64);
                self.finish(target, Class::I64)
            }
            Rvalue::SizeFrom(source) => {
                self.measure(*source, true)?;
                self.finish(target, Class::I64)
            }
            Rvalue::AlignFrom(source) => {
                self.measure(*source, false)?;
                self.finish(target, Class::I64)
            }
            Rvalue::ConstValue(index) => {
                let concrete = self.lookup(*index)?;
                match self.types.view(concrete) {
                    View::Const(number) => self.f.code.i64_const(number as i64),
                    _ => return no("a term is not a number"),
                }
                self.finish(target, Class::I64)
            }
            Rvalue::IsSame(left, right) => {
                self.push_table(*left)?;
                self.push_table(*right)?;
                self.f.code.op(op::I32_EQ);
                self.finish(target, Class::I32)
            }
            Rvalue::FunctionPointer(callee) => {
                self.function_pointer(callee)?;
                self.finish(target, Class::I64)
            }
            Rvalue::CFunctionPointer(_) => no("foreign functions are outside v0"),
            Rvalue::TablePointer(index) => {
                let concrete = self.lookup(*index)?;
                let address = self.witness_address(concrete);
                self.f.code.i64_const(address as i64);
                self.finish(target, Class::I64)
            }
            Rvalue::StaticPointer(id) => {
                let address = self.static_address(*id)?;
                self.f.code.i64_const(address as i64);
                self.finish(target, Class::I64)
            }
            Rvalue::ThreadLocalPointer(id) => {
                let address = self.thread_local_address(*id)?;
                if self.carried.threaded {
                    self.f.code.global_get(crate::compiler::GLOBAL_TLS);
                    self.f.code.i32_const(address as i32);
                    self.f.code.op(op::I32_ADD);
                    self.f.code.op(op::I64_EXTEND_I32_U);
                } else {
                    self.f.code.i64_const(address as i64);
                }
                self.finish(target, Class::I64)
            }
            Rvalue::Intrinsic(name, sources) => self.intrinsic(target, slot, name, sources),
        }
    }

    pub fn assign_operand(&mut self, slot: Slot, target: Local, source: Operand) -> Lower<()> {
        match slot.class {
            Class::Zero => Ok(()),
            Class::Memory => {
                match (self.parts(slot), self.operand_parts(source)) {
                    (Some(to), Some(from)) => {
                        self.f.direct = true;
                        return self.copy_parts(&to, 0, &from, 0, slot.size);
                    }
                    _ => {}
                }
                self.move_operand(Addr::Frame(slot.index), source)
            }
            _ => {
                let class = self.push(source)?;
                self.finish(target, class)
            }
        }
    }

    fn construct_parts(
        &mut self,
        ty: Concrete,
        variant: u32,
        sources: &List<'_, Operand>,
        parts: &Vec<Part>,
    ) -> Lower<()> {
        let mut index: u64 = 0;
        for source in sources.clone() {
            let (offset, field) = self.field(ty, variant, index)?;
            index += 1;
            let info = self.info(field)?;
            match info.class {
                Class::Zero => {}
                Class::Memory => match self.operand_parts(source) {
                    Some(from) => self.copy_parts(parts, offset as u32, &from, 0, info.size)?,
                    None => match source {
                        Operand::Constant(_, 0) => {}
                        _ => {
                            let from = self.address(source)?;
                            let mut position = 0;
                            while position < parts.len() {
                                let part = parts[position];
                                position += 1;
                                if part.offset < offset as u32 || (part.offset as u64) >= offset + info.size {
                                    continue;
                                }
                                let at = self.offset(from, part.offset - offset as u32);
                                self.load(at, part.scalar)?;
                                self.f.code.local_set(part.local);
                            }
                        }
                    },
                },
                class => {
                    let part = self.part_at(parts, offset as u32)?;
                    if scalar_class(part.scalar) != class {
                        return no("a field has another class than its part");
                    }
                    self.push(source)?;
                    self.f.code.local_set(part.local);
                }
            }
        }
        self.f.direct = true;
        Ok(())
    }

    fn extract_part(&mut self, parts: &Vec<Part>, offset: u32, field: Concrete, slot: Slot, target: Local) -> Lower<()> {
        let info = self.info(field)?;
        match info.class {
            Class::Zero => Ok(()),
            Class::Memory => match self.parts(slot) {
                Some(to) => {
                    self.f.direct = true;
                    self.copy_parts(&to, 0, parts, offset, info.size)
                }
                None => {
                    let to = self.target_addr(slot)?;
                    let mut position = 0;
                    while position < parts.len() {
                        let part = parts[position];
                        position += 1;
                        if part.offset < offset || (part.offset as u64) >= offset as u64 + info.size {
                            continue;
                        }
                        let store = self.store_op(part.scalar)?;
                        let at = self.offset(to, part.offset - offset);
                        let base = self.push_base(at);
                        self.f.code.local_get(part.local);
                        self.f.code.memory(store, base);
                    }
                    Ok(())
                }
            },
            class => {
                let part = self.part_at(parts, offset)?;
                if scalar_class(part.scalar) != class {
                    return no("a field has another class than its part");
                }
                self.f.code.local_get(part.local);
                self.finish(target, class)
            }
        }
    }

    pub fn fetch_into(&mut self, from: Addr, ty: Concrete, slot: Slot, target: Local) -> Lower<()> {
        let info = self.info(ty)?;
        match info.class {
            Class::Zero => Ok(()),
            Class::Memory => {
                match self.parts(slot) {
                    Some(parts) => {
                        self.f.direct = true;
                        return self.load_parts(from, &parts);
                    }
                    None => {}
                }
                let to = self.target_addr(slot)?;
                self.copy(to, from, info.size);
                Ok(())
            }
            _ => {
                let scalar = self.scalar(ty)?;
                self.load(from, scalar)?;
                self.finish(target, info.class)
            }
        }
    }

    fn assign_cast(
        &mut self,
        kind: CastKind,
        from: Ty,
        to: Ty,
        source: Operand,
        slot: Slot,
        target: Local,
    ) -> Lower<()> {
        let origin = self.scalar_of_ty(from)?;
        let goal = self.scalar_of_ty(to)?;
        if is_wide(origin) || is_wide(goal) {
            return self.wide_cast(kind, origin, goal, source, slot, target);
        }
        self.cast(kind, origin, goal, source)?;
        self.finish(target, scalar_class(goal))
    }

    fn row_base(&self, key: u32) -> u32 {
        self.rows_base + key * self.witness_count * 4
    }

    pub fn push_row_entry(&mut self, table: Operand, key: Key) -> Lower<()> {
        let found = self.key(key);
        match found {
            Some(index) => {
                let base = self.row_base(index);
                self.push_pointer(table)?;
                self.f.code.memory(op::I32_LOAD, 0);
                self.f.code.i32_const(2);
                self.f.code.op(op::I32_SHL);
                self.f.code.memory(op::I32_LOAD, base);
            }
            None => {
                self.f.code.unreachable();
                self.f.code.i32_const(0);
            }
        }
        Ok(())
    }

    fn measure(&mut self, source: GenericArg, wants_size: bool) -> Lower<()> {
        match source {
            GenericArg::Known(index) => {
                let concrete = self.lookup(index)?;
                let info = self.info(concrete)?;
                let number = if wants_size { info.size } else { info.align };
                self.f.code.i64_const(number as i64);
                Ok(())
            }
            GenericArg::FromTable(table) => {
                let key = if wants_size { Key::Size(None) } else { Key::Align(None) };
                self.push_row_entry(table, key)?;
                self.f.code.op(op::I64_EXTEND_I32_U);
                Ok(())
            }
            GenericArg::TablePart(table, part) => {
                let key = if wants_size {
                    Key::Size(Some(part))
                } else {
                    Key::Align(Some(part))
                };
                self.push_row_entry(table, key)?;
                self.f.code.op(op::I64_EXTEND_I32_U);
                Ok(())
            }
        }
    }

    fn push_table(&mut self, source: GenericArg) -> Lower<()> {
        match source {
            GenericArg::Known(index) => {
                let concrete = self.lookup(index)?;
                let address = self.witness_address(concrete);
                self.f.code.i32_const(address as i32);
                Ok(())
            }
            GenericArg::FromTable(table) => self.push_pointer(table),
            GenericArg::TablePart(table, part) => self.push_row_entry(table, Key::Table(part)),
        }
    }

    pub fn generic(&self, source: GenericArg) -> Lower<Concrete> {
        match source {
            GenericArg::Known(index) => self.lookup(index),
            _ => no("a generic argument comes from a table"),
        }
    }

    pub fn known_all(&self, sources: &List<'_, GenericArg>) -> Lower<Vec<Concrete>> {
        let mut found: Vec<Concrete> = Vec::new();
        for source in sources.clone() {
            found.push(self.generic(source)?);
        }
        Ok(found)
    }

    pub fn constant_of(
        &mut self,
        witness: Concrete,
        trait_id: ItemId,
        index: u32,
    ) -> Lower<ConstantSource> {
        let mut witness = witness;
        let mut trait_id = trait_id;
        let mut index = index;
        let mut steps = 0;
        while steps < 64 {
            steps += 1;
            let id = match self.types.view(witness) {
                View::Witness(id) => id,
                _ => return no("a constant of something that is not a witness"),
            };
            let found = match self.types.declaration(id) {
                Some(Declaration::Impl(found)) => found,
                _ => return no("a witness without an impl"),
            };
            if found.trait_id != trait_id {
                return no("a constant of another trait");
            }
            let mut wanted: Option<ImplConstant> = None;
            let mut position = 0;
            for constant in found.constants.clone() {
                if position == index {
                    wanted = Some(constant);
                }
                position += 1;
            }
            match wanted {
                Some(ImplConstant::InStatic(id)) => return Ok(ConstantSource::Static(id)),
                Some(ImplConstant::Forwarded(parameter, inner_trait, inner_index)) => {
                    witness = match self.types.argument(witness, parameter) {
                        Ok(inner) => inner,
                        Err(_) => return no("a forwarded constant has no witness"),
                    };
                    trait_id = inner_trait;
                    index = inner_index;
                }
                Some(ImplConstant::ConstParameter(parameter)) => {
                    let argument = match self.types.argument(witness, parameter) {
                        Ok(argument) => argument,
                        Err(_) => return no("a constant parameter has no value"),
                    };
                    return match self.types.view(argument) {
                        View::Const(number) => Ok(ConstantSource::Number(number)),
                        _ => no("a constant parameter is not a number"),
                    };
                }
                None => return no("a witness has no such constant"),
            }
        }
        no("constants forward to each other without end")
    }

    pub fn read_constant(
        &mut self,
        target: Local,
        source: GenericArg,
        trait_id: ItemId,
        index: u32,
    ) -> Lower<()> {
        let slot = self.slot(target)?;
        match source {
            GenericArg::Known(term) => {
                let witness = self.lookup(term)?;
                match self.constant_of(witness, trait_id, index)? {
                    ConstantSource::Static(id) => {
                        let address = self.static_address(id)?;
                        let from = self.absolute(address);
                        self.fetch_into(from, slot.ty, slot, target)
                    }
                    ConstantSource::Number(number) => {
                        self.f.code.i64_const(number as i64);
                        self.finish(target, Class::I64)
                    }
                }
            }
            GenericArg::FromTable(table) => {
                self.push_row_entry(table, Key::Constant(None, trait_id, index))?;
                let from = self.temp(ValType::I32);
                self.f.code.local_set(from);
                self.fetch_into(Addr::Local(from, 0), slot.ty, slot, target)
            }
            GenericArg::TablePart(table, part) => {
                self.push_row_entry(table, Key::Constant(Some(part), trait_id, index))?;
                let from = self.temp(ValType::I32);
                self.f.code.local_set(from);
                self.fetch_into(Addr::Local(from, 0), slot.ty, slot, target)
            }
        }
    }

    pub fn absolute(&self, address: u32) -> Addr {
        Addr::Fixed(address)
    }

    pub fn bulk(&mut self, target: Local, operation: BulkOp, operands: &List<'_, Operand>) -> Lower<()> {
        let mut sources: Vec<Operand> = Vec::new();
        for operand in operands.clone() {
            sources.push(operand);
        }
        if sources.len() != 3 {
            return no("a bulk operation without three operands");
        }
        self.push_pointer(sources[0])?;
        match operation {
            BulkOp::CopyBytes | BulkOp::CopyNonoverlapping => {
                self.push_pointer(sources[1])?;
                self.push_pointer(sources[2])?;
                self.f.code.memory_copy();
                Ok(())
            }
            BulkOp::FillBytes => {
                self.push_class(sources[1], Class::I32)?;
                self.push_pointer(sources[2])?;
                self.f.code.memory_fill();
                Ok(())
            }
            BulkOp::CompareBytes => {
                self.push_pointer(sources[1])?;
                self.push_pointer(sources[2])?;
                self.call_slot(self.runtime.compare_bytes);
                self.finish(target, Class::I32)
            }
        }
    }
}

pub enum ConstantSource {
    Static(ItemId),
    Number(u64),
}
