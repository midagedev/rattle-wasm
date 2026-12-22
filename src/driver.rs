use crate::classes::Class;
use crate::compiler::{
    ABORT_STACK, Addr, CELL_BREAK, CELL_FIRST_REGION, Compiler, FIRST_PAGE, FIXED_IMPORTS, Func,
    GLOBAL_LIMIT, GLOBAL_SP, GLOBAL_TLS, Job, Key, Lower, REGION_SLOTS, Slot, no,
};
use crate::image::Image;
use crate::parts::{Leaf, Passing, leaf_type};
use crate::rvalue::ConstantSource;
use crate::statement::Written;
use crate::wasm::code::{Code, ValType, op};
use crate::wasm::module::{FuncType, Module};
use base::ItemId;
use layout::{Concrete, Environment};
use mir::{Entry, Function};
use std::collections::HashMap;

const ZERO_GAP: usize = 24;

pub struct Output {
    pub wasm: Vec<u8>,
    pub passes: u32,
    pub functions: u32,
    pub witnesses: u32,
    pub keys: u32,
}

impl<'p> Compiler<'p> {
    pub fn build(&mut self, main: ItemId) -> Lower<Output> {
        if self.program.function(main).is_none() {
            return no("the program has no main");
        }
        let mut passes = 0;
        loop {
            passes += 1;
            self.pass(main)?;
            if !self.changed {
                break;
            }
            if passes >= self.options.max_passes {
                return no("the tables of witnesses did not settle");
            }
        }
        Ok(Output {
            wasm: self.module.finish(self.import_count),
            passes,
            functions: self.module.function_count(),
            witnesses: self.witness_count,
            keys: self.key_count,
        })
    }

    fn reset(&mut self) {
        self.module = Module::new();
        self.instances = HashMap::new();
        self.queue = Vec::new();
        self.later = Vec::new();
        self.later_taken = 0;
        self.compiling = None;
        self.elements = Vec::new();
        self.element_of_slot = HashMap::new();
        self.image = Image::new(self.data_base());
        self.statics = HashMap::new();
        self.thread_locals = HashMap::new();
        self.tls_bytes = 0;
        self.tls_align = 16;
        self.cells = 0;
        self.messages = HashMap::new();
        self.constants = HashMap::new();
        self.unsupported = Vec::new();
        self.census = HashMap::new();
        self.changed = false;
        self.witness_count = self.carried.witnesses.len() as u32;
        self.key_count = self.carried.keys.len() as u32;
        self.import_count = FIXED_IMPORTS + self.carried.imports.len() as u32;
        if self.carried.threaded {
            self.import_count += 1;
        }
    }

    fn add_imports(&mut self) {
        let mut one: Vec<ValType> = Vec::new();
        one.push(ValType::I32);
        self.module
            .add_import("rattle", "abort", &FuncType::new(one, Vec::new()));
        let mut two: Vec<ValType> = Vec::new();
        two.push(ValType::I32);
        two.push(ValType::I32);
        self.module
            .add_import("rattle", "trap", &FuncType::new(two, Vec::new()));
        let mut floats: Vec<ValType> = Vec::new();
        floats.push(ValType::F64);
        floats.push(ValType::F64);
        let mut float: Vec<ValType> = Vec::new();
        float.push(ValType::F64);
        self.module
            .add_import("rattle", "remainder", &FuncType::new(floats, float));
        let mut index = 0;
        while index < self.carried.imports.len() {
            let shape = self.carried.imports[index].shape;
            let (from, each) = if shape == crate::compiler::SHAPE_FUSED {
                ("rattle", ValType::F64)
            } else if shape == crate::compiler::SHAPE_FUSED_SINGLE {
                ("rattle", ValType::F32)
            } else {
                ("sys", ValType::I64)
            };
            let mut params: Vec<ValType> = Vec::new();
            let mut position = 0;
            while position < self.carried.imports[index].arity {
                params.push(each);
                position += 1;
            }
            let mut results: Vec<ValType> = Vec::new();
            results.push(each);
            let name = self.carried.imports[index].name.clone();
            self.module
                .add_import(from, name.as_str(), &FuncType::new(params, results));
            index += 1;
        }
        if self.carried.threaded {
            let mut params: Vec<ValType> = Vec::new();
            params.push(ValType::I32);
            params.push(ValType::I64);
            params.push(ValType::I32);
            params.push(ValType::I32);
            let mut results: Vec<ValType> = Vec::new();
            results.push(ValType::I32);
            self.module
                .add_import("rattle", "spawn", &FuncType::new(params, results));
        }
    }

    fn pass(&mut self, main: ItemId) -> Lower<()> {
        self.reset();
        self.add_imports();
        let top = FIRST_PAGE + self.options.stack_bytes;
        self.module.add_global(ValType::I32, true, top as i64);
        self.module.add_global(ValType::I32, true, 0);
        let threaded = self.carried.threaded;
        if threaded {
            self.module.add_global(ValType::I32, true, FIRST_PAGE as i64);
            self.module.add_global(ValType::I32, true, 0);
            self.cells = self
                .image
                .alloc((CELL_FIRST_REGION + 4 * REGION_SLOTS) as u64, 4);
        }
        self.declare_runtime();

        self.record_bytes = 8;
        self.records_base = self
            .image
            .alloc(self.witness_count as u64 * self.record_bytes as u64, 8);
        let mut number = 0;
        while number < self.witness_count {
            self.image
                .write_u32(self.records_base + number * self.record_bytes, number);
            number += 1;
        }
        self.rows_base = self
            .image
            .alloc(self.key_count as u64 * self.witness_count as u64 * 4, 4);

        let entry = self.instance(main, Vec::new())?;
        self.fill_rows();
        loop {
            let job = match self.queue.pop() {
                Some(job) => job,
                None => {
                    if self.later_taken >= self.later.len() {
                        break;
                    }
                    let waiting = &self.later[self.later_taken];
                    let job = Job {
                        id: waiting.id,
                        args: waiting.args.clone(),
                        slot: waiting.slot,
                    };
                    self.later_taken += 1;
                    job
                }
            };
            self.compile(job);
        }
        self.define_runtime(entry);

        self.module.set_elements(self.elements.clone());
        if threaded {
            let block = self.image.alloc(self.tls_bytes as u64, self.tls_align as u64);
            self.module.set_global_initial(GLOBAL_TLS, block as i64);
            let pages = (self.image.end() as u64 + 65535) / 65536;
            self.image
                .write_u32(self.cells + CELL_BREAK, (pages * 65536) as u32);
        }
        let end = self.image.end();
        let mut kept = self.image.bytes.len();
        while kept > 0 && self.image.bytes[kept - 1] == 0 {
            kept -= 1;
        }
        let mut pieces: Vec<(u32, u32)> = Vec::new();
        let mut index = 0;
        while index < kept {
            while index < kept && self.image.bytes[index] == 0 {
                index += 1;
            }
            let start = index;
            let mut last = index;
            while index < kept {
                if self.image.bytes[index] != 0 {
                    last = index + 1;
                } else if index - last >= ZERO_GAP {
                    break;
                }
                index += 1;
            }
            if last > start {
                let mut bytes: Vec<u8> = Vec::new();
                let mut position = start;
                while position < last {
                    bytes.push(self.image.bytes[position]);
                    position += 1;
                }
                let address = self.image.base + start as u32;
                pieces.push((address, bytes.len() as u32));
                self.module.add_data(address, bytes);
            }
        }
        let pages = (end as u64 + 65535) / 65536;
        self.module.memory_pages = pages as u32;
        self.module.set_global_initial(1, (pages * 65536) as i64);
        self.module.export_memory("memory");
        self.module.export_function("_start", self.runtime.start);
        if threaded {
            self.module.is_shared = true;
            self.define_init(pages as u32, &pieces);
            self.module.export_function("rattle_init", self.runtime.init);
            self.module.export_function("rattle_thread", self.runtime.thread);
        }
        self.module.export_function("rattle_map", self.runtime.map_pages);
        match self.statics.get(&ItemId::input_bounds()) {
            Some(address) => {
                let global = self.module.add_global(ValType::I32, false, *address as i64);
                self.module.export_global("rattle_inputs", global);
            }
            None => {}
        }
        Ok(())
    }

    fn fill_rows(&mut self) {
        let mut key_index = 0;
        while key_index < self.key_count {
            let key = self.carried.keys[key_index as usize].clone();
            let mut number = 0;
            while number < self.witness_count {
                let witness = self.carried.witnesses[number as usize];
                let value = match self.row_value(&key, witness) {
                    Ok(value) => value,
                    Err(_) => 0,
                };
                let at = self.rows_base + (key_index * self.witness_count + number) * 4;
                self.image.write_u32(at, value);
                number += 1;
            }
            key_index += 1;
        }
    }

    fn part_of(&mut self, witness: Concrete, part: Option<u32>) -> Lower<Concrete> {
        match part {
            None => Ok(witness),
            Some(index) => match self.types.part(witness, index) {
                Ok(found) => Ok(found),
                Err(_) => no("a witness has no such part"),
            },
        }
    }

    fn row_value(&mut self, key: &Key, witness: Concrete) -> Lower<u32> {
        match key {
            Key::Method(part, trait_id, index, more) => {
                let subject = self.part_of(witness, *part)?;
                let slot = self.method(subject, *trait_id, *index, more)?;
                Ok(self.table_index(slot))
            }
            Key::Size(part) => {
                let subject = self.part_of(witness, *part)?;
                Ok(self.info(subject)?.size as u32)
            }
            Key::Align(part) => {
                let subject = self.part_of(witness, *part)?;
                Ok(self.info(subject)?.align as u32)
            }
            Key::Table(part) => {
                let subject = self.part_of(witness, Some(*part))?;
                Ok(self.witness_address(subject))
            }
            Key::Constant(part, trait_id, index) => {
                let subject = self.part_of(witness, *part)?;
                match self.constant_of(subject, *trait_id, *index)? {
                    ConstantSource::Static(id) => self.static_address(id),
                    ConstantSource::Number(number) => {
                        let address = self.image.alloc(8, 8);
                        self.image.write_u64(address, number);
                        Ok(address)
                    }
                }
            }
        }
    }

    fn open_function(&mut self, function: &Function<'_>, args: &Vec<Concrete>) -> Lower<Environment> {
        let env = match self.types.instantiate(&function.generics, args.as_slice()) {
            Ok(env) => env,
            Err(_) => return no("a function's generic arguments do not fit"),
        };
        if !env.all_have_values() {
            return no("a function's terms have no values");
        }
        Ok(env)
    }

    pub fn signature(&mut self, id: ItemId, args: &Vec<Concrete>) -> Lower<u32> {
        let function = match self.program.function(id) {
            Some(function) => function,
            None => return no("a function has no body"),
        };
        let env = self.open_function(&function, args)?;
        let mut params: Vec<ValType> = Vec::new();
        let mut results: Vec<ValType> = Vec::new();
        let result = match env.resolve(function.result) {
            Ok(result) => result,
            Err(_) => return no("a function's result has no type"),
        };
        match self.passing(result)? {
            Passing::Nothing => {}
            Passing::Pointer => params.push(ValType::I32),
            Passing::Value(val_type) => results.push(val_type),
            Passing::Leaves(leaves) => {
                let mut position = 0;
                while position < leaves.len() {
                    results.push(leaf_type(leaves[position]));
                    position += 1;
                }
            }
        }
        for parameter in function.parameters.clone() {
            let concrete = match env.resolve(parameter) {
                Ok(concrete) => concrete,
                Err(_) => return no("a parameter has no type"),
            };
            match self.passing(concrete)? {
                Passing::Nothing => {}
                Passing::Pointer => params.push(ValType::I32),
                Passing::Value(val_type) => params.push(val_type),
                Passing::Leaves(leaves) => {
                    let mut position = 0;
                    while position < leaves.len() {
                        params.push(leaf_type(leaves[position]));
                        position += 1;
                    }
                }
            }
        }
        Ok(self.type_of(params, results))
    }

    fn compile(&mut self, job: Job) {
        let function = match self.program.function(job.id) {
            Some(function) => function,
            None => return,
        };
        self.f = Func::new();
        self.f.name = self.program.function_name(job.id);
        self.compiling = Some(job.id);
        let prepared = self.prepare(&function, &job);
        let copies = match prepared {
            Ok(copies) => copies,
            Err(reason) => {
                self.f.code = Code::new();
                self.trap(reason.as_str());
                let code = std::mem::replace(&mut self.f.code, Code::new());
                self.module.define_function(job.slot, Vec::new(), code);
                return;
            }
        };

        match function.entry {
            Entry::Start => self.body(function.body.clone()),
            Entry::Resume(tag, local, labels) => {
                self.coroutine(&tag, local, labels, function.body.clone())
            }
        }
        self.f.code.unreachable();

        let frame = (self.f.frame_max + 15) / 16 * 16;
        let mut code = Code::new();
        if self.f.fp_used {
            code.global_get(GLOBAL_SP);
            code.local_tee(self.f.sp0);
            code.i32_const(frame as i32);
            code.op(op::I32_SUB);
            if self.f.frame_align > 16 {
                code.i32_const(0 - (self.f.frame_align as i32));
                code.op(op::I32_AND);
            }
            code.local_tee(self.f.fp);
            if self.carried.threaded {
                code.global_get(GLOBAL_LIMIT);
            } else {
                code.i32_const(FIRST_PAGE as i32);
            }
            code.op(op::I32_LT_U);
            if frame + self.f.frame_align > FIRST_PAGE {
                code.local_get(self.f.fp);
                code.local_get(self.f.sp0);
                code.op(op::I32_GT_U);
                code.op(op::I32_OR);
            }
            code.if_();
            code.i32_const(ABORT_STACK);
            code.call(crate::compiler::IMPORT_ABORT);
            code.unreachable();
            code.end();
            code.local_get(self.f.fp);
            code.global_set(GLOBAL_SP);
        }
        code.append(&copies);
        let result_type = match self.f.result {
            Some(result) => result.class.val_type(),
            None => None,
        };
        match result_type {
            Some(val_type) => code.block_with(val_type),
            None => code.block(),
        }
        code.append(&self.f.code);
        code.end();
        if self.f.fp_used {
            code.local_get(self.f.sp0);
            code.global_set(GLOBAL_SP);
        }
        let mut position = 0;
        while position < self.f.result_parts.len() {
            code.local_get(self.f.result_parts[position].local);
            position += 1;
        }
        let locals = std::mem::replace(&mut self.f.wasm_locals, Vec::new());
        self.module.define_function(job.slot, locals, code);
        self.f = Func::new();
    }

    fn prepare(&mut self, function: &Function<'_>, job: &Job) -> Lower<Code> {
        let env = self.open_function(function, &job.args)?;
        self.f.env = Some(env);
        let result = self.resolve(function.result)?;
        let result_info = self.info(result)?;
        let mut next = 0;
        let result_leaves = match self.passing(result)? {
            Passing::Pointer => {
                self.f.result_pointer = 0;
                next = 1;
                None
            }
            Passing::Leaves(leaves) => Some(leaves),
            _ => None,
        };
        self.f.result = Some(Slot {
            ty: result,
            class: result_info.class,
            size: result_info.size,
            index: 0,
            parts: 0,
            borrowed: false,
        });

        let mut kinds: Vec<(Concrete, Class, u64, u64, u32)> = Vec::new();
        let mut split: Vec<Option<Vec<Leaf>>> = Vec::new();
        for parameter in function.parameters.clone() {
            let concrete = self.resolve(parameter)?;
            let info = self.info(concrete)?;
            let index = next;
            match self.passing(concrete)? {
                Passing::Nothing => split.push(None),
                Passing::Pointer => {
                    next += 1;
                    split.push(None);
                }
                Passing::Value(_) => {
                    next += 1;
                    split.push(None);
                }
                Passing::Leaves(leaves) => {
                    next += leaves.len() as u32;
                    split.push(Some(leaves));
                }
            }
            kinds.push((concrete, info.class, info.size, info.align, index));
        }
        self.f.wasm_params = next;
        self.f.fp = self.new_local(ValType::I32);
        self.f.sp0 = self.new_local(ValType::I32);
        match result_leaves {
            Some(leaves) => {
                let number = self.new_parts(&leaves, None);
                self.f.result_parts = self.f.parts[(number - 1) as usize].clone();
            }
            None => {}
        }

        let mut written = Written::new();
        let is_plain = match function.entry {
            Entry::Start => self.written(&function.body, &mut written),
            Entry::Resume(_, _, _) => false,
        };

        let mut position = 0;
        while position < kinds.len() {
            let (ty, class, size, align, index) = kinds[position];
            let mut parts = 0;
            let mut borrowed = false;
            let slot_index = match class {
                Class::Memory => match &split[position] {
                    Some(leaves) => {
                        let leaves = leaves.clone();
                        parts = self.new_parts(&leaves, Some(index));
                        self.frame_alloc(size, align)?
                    }
                    None => {
                        let mut is_kept = is_plain;
                        let mut at = 0;
                        while at < written.targets.len() {
                            if written.targets[at] as usize == position {
                                is_kept = false;
                            }
                            at += 1;
                        }
                        if is_kept {
                            borrowed = true;
                            index
                        } else {
                            let offset = self.frame_alloc(size, align)?;
                            self.copy(Addr::Frame(offset), Addr::Local(index, 0), size);
                            offset
                        }
                    }
                },
                _ => index,
            };
            self.f.locals.push(Slot {
                ty,
                class,
                size,
                index: slot_index,
                parts,
                borrowed,
            });
            position += 1;
        }
        for variable in function.variables.clone() {
            let concrete = self.resolve(variable)?;
            self.add_local(concrete)?;
        }
        if is_plain {
            self.fix_constants(kinds.len(), &written);
        }
        Ok(std::mem::replace(&mut self.f.code, Code::new()))
    }
}
