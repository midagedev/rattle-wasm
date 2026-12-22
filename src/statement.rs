use crate::classes::Class;
use crate::compiler::{
    ABORT_HEAP, ABORT_STACK, ABORT_TABLE, ABORT_TYPE, ABORT_USER, Addr, Compiler, Label, Lower, no,
};
use crate::wasm::code::{ValType, op};
use base::ItemId;
use layout::{Concrete, View};
use mir::{AbortKind, Arm, Body, Declaration, Generics, List, Operand, Rvalue, Statement, Term, Ty};

pub struct Written {
    pub targets: Vec<u32>,
    pub pointers: Vec<(u32, ItemId)>,
    pub built: Vec<(u32, u32, Vec<Operand>)>,
}

impl Written {
    pub fn new() -> Written {
        Written {
            targets: Vec::new(),
            pointers: Vec::new(),
            built: Vec::new(),
        }
    }
}

impl<'p> Compiler<'p> {
    pub fn body(&mut self, body: Body<'_>) {
        if self.f.is_resumed {
            let mut found: Vec<u32> = Vec::new();
            crate::resume::labels_of(&body, false, &mut found);
            if !found.is_empty() {
                self.resumed_body(body);
                return;
            }
        }
        for statement in body {
            self.guarded(&statement);
        }
    }

    pub fn guarded(&mut self, statement: &Statement<'_>) {
        let code_mark = self.f.code.len();
        let control_mark = self.f.control.len();
        let temps_mark = self.temps_mark();
        let locals_mark = self.f.locals.len();
        match self.statement(statement) {
            Ok(()) => {}
            Err(reason) => {
                self.f.code.bytes.truncate(code_mark);
                self.f.control.truncate(control_mark);
                self.f.locals.truncate(locals_mark);
                self.trap(reason.as_str());
            }
        }
        self.temps_release(temps_mark);
    }

    pub fn written(&self, body: &Body<'_>, found: &mut Written) -> bool {
        let mut plain = true;
        for statement in body.clone() {
            match statement {
                Statement::Assign(target, rvalue) => {
                    found.targets.push(target);
                    match rvalue {
                        Rvalue::StaticPointer(id) => found.pointers.push((target, id)),
                        Rvalue::Construct(_, variant, sources) => {
                            let mut fields: Vec<Operand> = Vec::new();
                            for source in sources {
                                fields.push(source);
                            }
                            found.built.push((target, variant, fields));
                        }
                        _ => {}
                    }
                }
                Statement::Bulk(target, _, _) => found.targets.push(target),
                Statement::Call(target, _, _) => found.targets.push(target),
                Statement::ReadConstant(target, _, _, _) => found.targets.push(target),
                Statement::Vector(_, _) => plain = false,
                Statement::WithStorage(target, _, inner) => {
                    found.targets.push(target);
                    plain = self.written(&inner, found) && plain;
                }
                Statement::WithWitness(_, _, _, _, inner) => {
                    plain = self.written(&inner, found) && plain;
                }
                Statement::Cond(_, on_true, on_false) => {
                    plain = self.written(&on_true, found) && plain;
                    plain = self.written(&on_false, found) && plain;
                }
                Statement::Switch(_, arms, otherwise) => {
                    for arm in arms.clone() {
                        plain = self.written(&arm.body, found) && plain;
                    }
                    plain = self.written(&otherwise, found) && plain;
                }
                Statement::Block(inner) => plain = self.written(&inner, found) && plain,
                Statement::Loop(inner) => plain = self.written(&inner, found) && plain,
                _ => {}
            }
        }
        plain
    }

    fn statement(&mut self, statement: &Statement<'_>) -> Lower<()> {
        self.count_statement(statement);
        let target = match statement {
            Statement::Assign(target, _) => Some(*target),
            Statement::Vector(target, _) => Some(*target),
            Statement::Bulk(target, _, _) => Some(*target),
            Statement::Call(target, _, _) => Some(*target),
            Statement::ReadConstant(target, _, _, _) => Some(*target),
            _ => None,
        };
        self.f.direct = false;
        self.simple(statement)?;
        match target {
            Some(local) => {
                let slot = self.slot(local)?;
                if slot.parts != 0 && !self.f.direct {
                    self.reload(slot)?;
                }
                self.f.direct = false;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn simple(&mut self, statement: &Statement<'_>) -> Lower<()> {
        match statement {
            Statement::Assign(target, rvalue) => self.assign(*target, rvalue),
            Statement::Store(place, source) => {
                let (to, _) = self.place(place)?;
                self.move_operand(to, *source)
            }
            Statement::Vector(target, operation) => self.vector(*target, operation),
            Statement::Bulk(target, operation, operands) => {
                self.bulk(*target, *operation, operands)
            }
            Statement::Call(target, callee, operands) => self.call(*target, callee, operands),
            Statement::ReadConstant(target, source, trait_id, index) => {
                self.read_constant(*target, *source, *trait_id, *index)
            }
            Statement::WithStorage(target, ty, body) => {
                let concrete = self.resolve(*ty)?;
                let info = self.info(concrete)?;
                let saved = self.f.frame_top;
                let offset = self.frame_alloc(info.size, info.align)?;
                self.push_address_wide(Addr::Frame(offset));
                self.store_local(*target)?;
                self.body(body.clone());
                self.f.frame_top = saved;
                Ok(())
            }
            Statement::WithWitness(table, trait_id, terms, variables, body) => {
                self.with_witness(*table, *trait_id, terms, variables, body)
            }
            Statement::Cond(test, on_true, on_false) => {
                self.push_class(*test, Class::I32)?;
                self.steer_cond(on_true, on_false);
                self.f.code.if_();
                self.f.control.push(Label::Other);
                self.body(on_true.clone());
                if !on_false.is_empty() {
                    self.f.code.else_();
                    self.body(on_false.clone());
                }
                self.f.code.end();
                self.f.control.pop();
                Ok(())
            }
            Statement::Switch(source, arms, otherwise) => self.switch(*source, arms, otherwise),
            Statement::Block(body) => {
                self.f.code.block();
                self.f.control.push(Label::Block);
                self.body(body.clone());
                self.f.code.end();
                self.f.control.pop();
                Ok(())
            }
            Statement::Loop(body) => {
                self.f.code.loop_();
                self.f.control.push(Label::Loop);
                self.body(body.clone());
                self.f.code.br(0);
                self.f.code.end();
                self.f.control.pop();
                Ok(())
            }
            Statement::Exit(depth) => {
                let mut wanted = *depth;
                let mut position = self.f.control.len();
                while position > 0 {
                    position -= 1;
                    if self.f.control[position] != Label::Other {
                        if wanted == 0 {
                            let relative = self.f.control.len() - 1 - position;
                            self.f.code.br(relative as u32);
                            return Ok(());
                        }
                        wanted -= 1;
                    }
                }
                no("an exit leaves the function")
            }
            Statement::Return(source) => self.return_(*source),
            Statement::Label(_) => {
                self.arrive();
                Ok(())
            }
            Statement::Abort(kind) => {
                let number = match kind {
                    AbortKind::UserAbort => ABORT_USER,
                    AbortKind::StackOverflow => ABORT_STACK,
                    AbortKind::HeapOverflow => ABORT_HEAP,
                    AbortKind::TypeOverflow => ABORT_TYPE,
                    AbortKind::TableOverflow => ABORT_TABLE,
                };
                self.abort(number);
                Ok(())
            }
            Statement::Unreachable => {
                self.f.code.unreachable();
                Ok(())
            }
        }
    }

    fn return_(&mut self, source: Operand) -> Lower<()> {
        let result = match self.f.result {
            Some(result) => result,
            None => return no("no function is open"),
        };
        match result.class {
            Class::Zero => {}
            Class::Memory => {
                if self.f.result_parts.is_empty() {
                    let to = Addr::Local(self.f.result_pointer, 0);
                    self.move_operand(to, source)?;
                } else {
                    let to = self.f.result_parts.clone();
                    match self.operand_parts(source) {
                        Some(from) => self.copy_parts(&to, 0, &from, 0, result.size)?,
                        None => match source {
                            Operand::Constant(_, 0) => {}
                            _ => {
                                let from = self.address(source)?;
                                self.load_parts(from, &to)?;
                            }
                        },
                    }
                }
            }
            _ => {
                self.push_class(source, result.class)?;
            }
        }
        self.f.code.br(self.f.control.len() as u32);
        Ok(())
    }

    fn switch(&mut self, source: Operand, arms: &List<'_, Arm<'_>>, otherwise: &Body<'_>) -> Lower<()> {
        let class = self.operand_class(source)?;
        let ty = self.operand_type(source)?;
        let is_wide = class == Class::Memory && self.is_wide_type(ty);
        let is_long = match class {
            Class::I32 => false,
            Class::I64 => true,
            _ => {
                if !is_wide {
                    return no("a switch on a value that is not an integer");
                }
                true
            }
        };
        let count = arms.len() as u32;
        let scalar = self.scalar(ty)?;
        let bits = crate::classes::int_width(scalar);
        let (value, high) = if is_wide {
            self.halves(source)?
        } else {
            let narrow = self.temp(if is_long { ValType::I64 } else { ValType::I32 });
            self.push(source)?;
            self.f.code.local_set(narrow);
            (narrow, 0)
        };

        let mut largest: u128 = 0;
        let mut keys: Vec<(u128, u32)> = Vec::new();
        let mut number = 0;
        for arm in arms.clone() {
            for key in arm.keys.clone() {
                let key = if bits < 128 { key & ((1u128 << bits) - 1) } else { key };
                if key > largest {
                    largest = key;
                }
                keys.push((key, number));
            }
            number += 1;
        }

        self.f.code.block();
        self.f.control.push(Label::Other);
        self.f.code.block();
        self.f.control.push(Label::Other);
        let mut opened = 0;
        while opened < count {
            self.f.code.block();
            self.f.control.push(Label::Other);
            opened += 1;
        }

        self.steer_switch(arms, otherwise);

        let is_dense = !is_long
            && bits >= 32
            && largest < 512
            && (largest as usize) < keys.len() * 4 + 8;
        if is_dense || (!is_long && bits < 32 && largest < 512 && !crate::classes::is_signed(scalar)) {
            let mut table: Vec<u32> = Vec::new();
            let mut slot: u128 = 0;
            while slot <= largest {
                table.push(count);
                slot += 1;
            }
            for key in keys.iter() {
                if table[key.0 as usize] == count {
                    table[key.0 as usize] = key.1;
                }
            }
            self.f.code.local_get(value);
            self.f.code.br_table(table.as_slice(), count);
        } else {
            for key in keys.iter() {
                self.f.code.local_get(value);
                if is_wide {
                    self.f.code.i64_const(key.0 as u64 as i64);
                    self.f.code.op(op::I64_EQ);
                    self.f.code.local_get(high);
                    self.f.code.i64_const((key.0 >> 64) as u64 as i64);
                    self.f.code.op(op::I64_EQ);
                    self.f.code.op(op::I32_AND);
                } else if is_long {
                    self.f.code.i64_const(key.0 as u64 as i64);
                    self.f.code.op(op::I64_EQ);
                } else {
                    self.f.code.i32_const(crate::operand::canonical_constant(scalar, key.0));
                    self.f.code.op(op::I32_EQ);
                }
                self.f.code.br_if(key.1);
            }
            self.f.code.br(count);
        }

        let mut index = 0;
        for arm in arms.clone() {
            self.f.code.end();
            self.f.control.pop();
            self.body(arm.body.clone());
            self.f.code.br(count - index);
            index += 1;
        }
        self.f.code.end();
        self.f.control.pop();
        self.body(otherwise.clone());
        self.f.code.end();
        self.f.control.pop();
        Ok(())
    }

    pub fn is_witness_of(&self, candidate: Concrete, trait_id: ItemId) -> bool {
        let id = match self.types.view(candidate) {
            View::Witness(id) => id,
            _ => return false,
        };
        let found = match self.types.declaration(id) {
            Some(Declaration::Impl(found)) => found,
            _ => return false,
        };
        let count = match self.types.argument_count(candidate) {
            Ok(count) => count,
            Err(_) => return false,
        };
        found.trait_id == trait_id && count == found.generics.parameter_count as usize
    }

    pub fn term_values(&self) -> Lower<Vec<Concrete>> {
        let mut values: Vec<Concrete> = Vec::new();
        let count = match &self.f.env {
            Some(env) => env.len(),
            None => return no("no function is open"),
        };
        let mut index = 0;
        while index < count {
            values.push(self.lookup(index)?);
            index += 1;
        }
        Ok(values)
    }

    fn with_witness(
        &mut self,
        table: Operand,
        trait_id: ItemId,
        terms: &List<'_, Term<'_>>,
        variables: &List<'_, Ty>,
        body: &Body<'_>,
    ) -> Lower<()> {
        let mut candidates: Vec<(u32, Concrete)> = Vec::new();
        let mut index = 0;
        while index < self.witness_count {
            let candidate = self.carried.witnesses[index as usize];
            if self.is_witness_of(candidate, trait_id) {
                candidates.push((index, candidate));
            }
            index += 1;
        }
        if candidates.is_empty() {
            self.f.code.unreachable();
            return Ok(());
        }

        let number = self.temp(ValType::I32);
        self.push_pointer(table)?;
        self.f.code.memory(op::I32_LOAD, 0);
        self.f.code.local_set(number);

        let outer = self.term_values()?;
        let count = candidates.len() as u32;
        self.f.code.block();
        self.f.control.push(Label::Other);
        let mut opened = 0;
        while opened < count {
            self.f.code.block();
            self.f.control.push(Label::Other);
            opened += 1;
        }
        let mut position = 0;
        while position < count {
            self.f.code.local_get(number);
            self.f.code.i32_const(candidates[position as usize].0 as i32);
            self.f.code.op(op::I32_EQ);
            self.f.code.br_if(position);
            position += 1;
        }
        self.f.code.unreachable();

        position = 0;
        while position < count {
            self.f.code.end();
            self.f.control.pop();
            let code_mark = self.f.code.len();
            let control_mark = self.f.control.len();
            let locals_mark = self.f.locals.len();
            let opened = self.open(&outer, candidates[position as usize].1, terms, variables, body);
            match opened {
                Ok(()) => {}
                Err(reason) => {
                    self.f.code.bytes.truncate(code_mark);
                    self.f.control.truncate(control_mark);
                    self.trap(reason.as_str());
                }
            }
            self.f.locals.truncate(locals_mark);
            self.f.code.br(count - 1 - position);
            position += 1;
        }
        self.f.code.end();
        self.f.control.pop();
        Ok(())
    }

    fn open(
        &mut self,
        outer: &Vec<Concrete>,
        witness: Concrete,
        terms: &List<'_, Term<'_>>,
        variables: &List<'_, Ty>,
        body: &Body<'_>,
    ) -> Lower<()> {
        let mut arguments = outer.clone();
        arguments.push(witness);
        let generics = Generics {
            parameter_count: arguments.len() as u32,
            terms: terms.clone(),
        };
        let inner = match self.types.instantiate(&generics, arguments.as_slice()) {
            Ok(inner) => inner,
            Err(_) => return no("a witness does not open here"),
        };
        if !inner.all_have_values() {
            return no("a term has no value under a witness");
        }
        let saved = std::mem::replace(&mut self.f.env, Some(inner));
        let mut result = Ok(());
        for variable in variables.clone() {
            let added = match self.resolve(variable) {
                Ok(concrete) => self.add_local(concrete),
                Err(reason) => Err(reason),
            };
            match added {
                Ok(()) => {}
                Err(reason) => {
                    result = Err(reason);
                    break;
                }
            }
        }
        if result.is_ok() {
            self.body(body.clone());
        }
        self.f.env = saved;
        result
    }
}
