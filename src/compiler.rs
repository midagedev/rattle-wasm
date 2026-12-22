use crate::classes::{Class, Info, Scalar, scalar_class, scalar_of};
use crate::image::Image;
use crate::parts::{Leaf, Part};
use crate::program::Program;
use crate::wasm::code::{Code, ValType, op};
use crate::wasm::module::{FuncType, Module};
use base::ItemId;
use layout::{Concrete, Environment, Types, View};
use mir::{Ty, TermIndex};
use std::collections::HashMap;

pub type Lower<T> = Result<T, String>;

pub fn no<T>(text: &str) -> Lower<T> {
    Err(String::from(text))
}

pub const FIRST_PAGE: u32 = 65536;
pub const ABORT_USER: i32 = 0;
pub const ABORT_STACK: i32 = 1;
pub const ABORT_HEAP: i32 = 2;
pub const ABORT_TYPE: i32 = 3;
pub const ABORT_TABLE: i32 = 4;

pub const IMPORT_ABORT: u32 = 0;
pub const IMPORT_TRAP: u32 = 1;
pub const IMPORT_REMAINDER: u32 = 2;
pub const FIXED_IMPORTS: u32 = 3;
pub const COPY_INLINE: u64 = 32;

pub const GLOBAL_SP: u32 = 0;
pub const GLOBAL_HEAP: u32 = 1;
pub const GLOBAL_LIMIT: u32 = 2;
pub const GLOBAL_TLS: u32 = 3;

pub const CELL_LOCK: u32 = 0;
pub const CELL_BREAK: u32 = 4;
pub const CELL_REGIONS: u32 = 8;
pub const CELL_FIRST_REGION: u32 = 12;
pub const REGION_SLOTS: u32 = 32;

#[derive(Clone, Copy)]
pub struct Options {
    pub stack_bytes: u32,
    pub thread_stack_bytes: u32,
    pub max_passes: u32,
}

impl Options {
    pub fn new() -> Options {
        Options {
            stack_bytes: 8 << 20,
            thread_stack_bytes: 2 << 20,
            max_passes: 12,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Key {
    Method(Option<u32>, ItemId, u32, Vec<Concrete>),
    Size(Option<u32>),
    Align(Option<u32>),
    Table(u32),
    Constant(Option<u32>, ItemId, u32),
}

pub const SHAPE_SYSTEM: u32 = 0;
pub const SHAPE_FUSED: u32 = 1;
pub const SHAPE_FUSED_SINGLE: u32 = 2;

pub struct SystemImport {
    pub name: String,
    pub arity: u32,
    pub shape: u32,
}

pub struct Carried {
    pub witnesses: Vec<Concrete>,
    pub keys: Vec<Key>,
    pub imports: Vec<SystemImport>,
    pub threaded: bool,
}

impl Carried {
    pub fn new() -> Carried {
        Carried {
            witnesses: Vec::new(),
            keys: Vec::new(),
            imports: Vec::new(),
            threaded: false,
        }
    }
}

pub struct Instance {
    pub args: Vec<Concrete>,
    pub slot: u32,
}

pub struct Job {
    pub id: ItemId,
    pub args: Vec<Concrete>,
    pub slot: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Block,
    Loop,
    Other,
}

#[derive(Clone, Copy)]
pub struct Slot {
    pub ty: Concrete,
    pub class: Class,
    pub size: u64,
    pub index: u32,
    pub parts: u32,
    pub borrowed: bool,
}

#[derive(Clone, Copy)]
pub enum Addr {
    Frame(u32),
    Local(u32, u32),
    Fixed(u32),
}

pub struct Runtime {
    pub map_pages: u32,
    pub unmap_pages: u32,
    pub remap_pages: u32,
    pub compare_bytes: u32,
    pub mul_high: u32,
    pub mul_wide: u32,
    pub shl_wide: u32,
    pub shr_wide: u32,
    pub sar_wide: u32,
    pub divide_wide: u32,
    pub start: u32,
    pub map_locked: u32,
    pub unmap_locked: u32,
    pub region_take: u32,
    pub region_give: u32,
    pub spawn: u32,
    pub thread: u32,
    pub init: u32,
}

pub struct Unsupported {
    pub function: String,
    pub reason: String,
}

pub struct Func {
    pub name: String,
    pub env: Option<Environment>,
    pub locals: Vec<Slot>,
    pub fixed: Vec<u32>,
    pub code: Code,
    pub wasm_params: u32,
    pub wasm_locals: Vec<ValType>,
    pub control: Vec<Label>,
    pub frame_top: u32,
    pub frame_max: u32,
    pub frame_align: u32,
    pub fp: u32,
    pub fp_used: bool,
    pub sp0: u32,
    pub result: Option<Slot>,
    pub result_pointer: u32,
    pub temps_used: Vec<(ValType, u32)>,
    pub temps_free: Vec<(ValType, u32)>,
    pub parts: Vec<Vec<Part>>,
    pub result_parts: Vec<Part>,
    pub pair_parts: Option<Vec<Part>>,
    pub pair_stored: u32,
    pub direct: bool,
    pub is_resumed: bool,
    pub resume: u32,
}

impl Func {
    pub fn new() -> Func {
        Func {
            name: String::new(),
            env: None,
            locals: Vec::new(),
            fixed: Vec::new(),
            code: Code::new(),
            wasm_params: 0,
            wasm_locals: Vec::new(),
            control: Vec::new(),
            frame_top: 0,
            frame_max: 0,
            frame_align: 16,
            fp: 0,
            fp_used: false,
            sp0: 0,
            result: None,
            result_pointer: 0,
            temps_used: Vec::new(),
            temps_free: Vec::new(),
            parts: Vec::new(),
            result_parts: Vec::new(),
            pair_parts: None,
            pair_stored: 0,
            direct: false,
            is_resumed: false,
            resume: 0,
        }
    }
}

pub struct Compiler<'p> {
    pub program: &'p Program,
    pub types: Types<'p>,
    pub options: Options,
    pub carried: Carried,
    pub changed: bool,
    pub witness_count: u32,
    pub key_count: u32,
    pub import_count: u32,
    pub record_bytes: u32,
    pub records_base: u32,
    pub rows_base: u32,
    pub module: Module,
    pub instances: HashMap<ItemId, Vec<Instance>>,
    pub queue: Vec<Job>,
    pub later: Vec<Job>,
    pub later_taken: usize,
    pub compiling: Option<ItemId>,
    pub elements: Vec<u32>,
    pub element_of_slot: HashMap<u32, u32>,
    pub image: Image,
    pub statics: HashMap<ItemId, u32>,
    pub pending_statics: Vec<ItemId>,
    pub thread_locals: HashMap<ItemId, u32>,
    pub tls_bytes: u32,
    pub tls_align: u32,
    pub cells: u32,
    pub messages: HashMap<String, (u32, u32)>,
    pub constants: HashMap<Vec<u8>, u32>,
    pub cells_done: Vec<bool>,
    pub runtime: Runtime,
    pub unsupported: Vec<Unsupported>,
    pub census: HashMap<String, u32>,
    pub leaf_memo: HashMap<Concrete, Option<Vec<Leaf>>>,
    pub f: Func,
}

impl<'p> Compiler<'p> {
    pub fn new(program: &'p Program, options: Options) -> Compiler<'p> {
        Compiler {
            program,
            types: Types::new(program.items()),
            options,
            carried: Carried::new(),
            changed: false,
            witness_count: 0,
            key_count: 0,
            import_count: FIXED_IMPORTS,
            record_bytes: 8,
            records_base: 0,
            rows_base: 0,
            module: Module::new(),
            instances: HashMap::new(),
            queue: Vec::new(),
            later: Vec::new(),
            later_taken: 0,
            compiling: None,
            elements: Vec::new(),
            element_of_slot: HashMap::new(),
            image: Image::new(0),
            statics: HashMap::new(),
            pending_statics: Vec::new(),
            thread_locals: HashMap::new(),
            tls_bytes: 0,
            tls_align: 16,
            cells: 0,
            messages: HashMap::new(),
            constants: HashMap::new(),
            cells_done: Vec::new(),
            runtime: Runtime {
                map_pages: 0,
                unmap_pages: 0,
                remap_pages: 0,
                compare_bytes: 0,
                mul_high: 0,
                mul_wide: 0,
                shl_wide: 0,
                shr_wide: 0,
                sar_wide: 0,
                divide_wide: 0,
                start: 0,
                map_locked: 0,
                unmap_locked: 0,
                region_take: 0,
                region_give: 0,
                spawn: 0,
                thread: 0,
                init: 0,
            },
            unsupported: Vec::new(),
            census: HashMap::new(),
            leaf_memo: HashMap::new(),
            f: Func::new(),
        }
    }

    pub fn data_base(&self) -> u32 {
        FIRST_PAGE + self.options.stack_bytes
    }

    pub fn info(&mut self, ty: Concrete) -> Lower<Info> {
        let layout = match self.types.layout(ty) {
            Ok(layout) => layout,
            Err(_) => return no("a type has no layout"),
        };
        let size = layout.size();
        let align = layout.align();
        if size == 0 {
            return Ok(Info {
                class: Class::Zero,
                size,
                align,
            });
        }
        if size > 0x7fff_0000 {
            return no("a type is larger than the address space");
        }
        let class = match self.types.view(ty) {
            View::Scalar(scalar) => match scalar_of(scalar) {
                Some(kind) => scalar_class(kind),
                None => return no("a scalar is a term"),
            },
            _ => Class::Memory,
        };
        Ok(Info { class, size, align })
    }

    pub fn scalar(&self, ty: Concrete) -> Lower<Scalar> {
        match self.types.view(ty) {
            View::Scalar(scalar) => match scalar_of(scalar) {
                Some(kind) => Ok(kind),
                None => no("a scalar is a term"),
            },
            _ => no("an operand is not a scalar"),
        }
    }

    pub fn resolve(&self, ty: Ty) -> Lower<Concrete> {
        match &self.f.env {
            Some(env) => match env.resolve(ty) {
                Ok(found) => Ok(found),
                Err(_) => no("a type has no value here"),
            },
            None => no("no function is open"),
        }
    }

    pub fn lookup(&self, index: TermIndex) -> Lower<Concrete> {
        match &self.f.env {
            Some(env) => match env.lookup(index) {
                Ok(found) => Ok(found),
                Err(_) => no("a term has no value here"),
            },
            None => no("no function is open"),
        }
    }

    pub fn scalar_of_ty(&self, ty: Ty) -> Lower<Scalar> {
        let concrete = self.resolve(ty)?;
        self.scalar(concrete)
    }

    pub fn slot(&self, local: u32) -> Lower<Slot> {
        if (local as usize) < self.f.locals.len() {
            Ok(self.f.locals[local as usize])
        } else {
            no("a local is out of range")
        }
    }

    pub fn fixed(&self, local: u32) -> u32 {
        if (local as usize) < self.f.fixed.len() {
            self.f.fixed[local as usize]
        } else {
            0
        }
    }

    pub fn new_local(&mut self, ty: ValType) -> u32 {
        self.f.wasm_locals.push(ty);
        self.f.wasm_params + (self.f.wasm_locals.len() as u32) - 1
    }

    pub fn temp(&mut self, ty: ValType) -> u32 {
        let mut position = 0;
        while position < self.f.temps_free.len() {
            if self.f.temps_free[position].0 == ty {
                let found = self.f.temps_free.swap_remove(position);
                self.f.temps_used.push(found);
                return found.1;
            }
            position += 1;
        }
        let local = self.new_local(ty);
        self.f.temps_used.push((ty, local));
        local
    }

    pub fn temps_mark(&self) -> usize {
        self.f.temps_used.len()
    }

    pub fn temps_release(&mut self, mark: usize) {
        while self.f.temps_used.len() > mark {
            match self.f.temps_used.pop() {
                Some(temp) => self.f.temps_free.push(temp),
                None => return,
            }
        }
    }

    pub fn frame_alloc(&mut self, size: u64, align: u64) -> Lower<u32> {
        let align = if align == 0 { 1 } else { align as u32 };
        if size > 0x4000_0000 {
            return no("a value is too large for the frame");
        }
        if align > self.f.frame_align {
            self.f.frame_align = align;
        }
        let start = (self.f.frame_top + align - 1) / align * align;
        let end = start + size as u32;
        if end > 0x4000_0000 {
            return no("a frame is too large");
        }
        self.f.frame_top = end;
        if end > self.f.frame_max {
            self.f.frame_max = end;
        }
        Ok(start)
    }

    pub fn add_local(&mut self, ty: Concrete) -> Lower<()> {
        let info = self.info(ty)?;
        let mut parts = 0;
        let index = match info.class.val_type() {
            Some(val_type) => self.new_local(val_type),
            None => {
                if info.class == Class::Memory {
                    match self.leaves(ty) {
                        Some(leaves) => parts = self.new_parts(&leaves, None),
                        None => {}
                    }
                    self.frame_alloc(info.size, info.align)?
                } else {
                    0
                }
            }
        };
        self.f.locals.push(Slot {
            ty,
            class: info.class,
            size: info.size,
            index,
            parts,
            borrowed: false,
        });
        Ok(())
    }

    pub fn push_base(&mut self, addr: Addr) -> u32 {
        match addr {
            Addr::Frame(offset) => {
                self.f.fp_used = true;
                self.f.code.local_get(self.f.fp);
                offset
            }
            Addr::Local(local, offset) => {
                self.f.code.local_get(local);
                offset
            }
            Addr::Fixed(address) => {
                self.f.code.i32_const(0);
                address
            }
        }
    }

    pub fn push_address(&mut self, addr: Addr) {
        let offset = self.push_base(addr);
        if offset != 0 {
            self.f.code.i32_const(offset as i32);
            self.f.code.op(op::I32_ADD);
        }
    }

    pub fn push_address_wide(&mut self, addr: Addr) {
        self.push_address(addr);
        self.f.code.op(op::I64_EXTEND_I32_U);
    }

    pub fn offset(&self, addr: Addr, more: u32) -> Addr {
        match addr {
            Addr::Frame(offset) => Addr::Frame(offset + more),
            Addr::Local(local, offset) => Addr::Local(local, offset + more),
            Addr::Fixed(address) => Addr::Fixed(address + more),
        }
    }

    pub fn copy(&mut self, to: Addr, from: Addr, size: u64) {
        if size == 0 {
            return;
        }
        if size == 1 || size == 2 || size == 4 || size == 8 {
            let (load, store) = match size {
                1 => (op::I32_LOAD8_U, op::I32_STORE8),
                2 => (op::I32_LOAD16_U, op::I32_STORE16),
                4 => (op::I32_LOAD, op::I32_STORE),
                _ => (op::I64_LOAD, op::I64_STORE),
            };
            let to_offset = self.push_base(to);
            let from_offset = self.push_base(from);
            self.f.code.memory(load, from_offset);
            self.f.code.memory(store, to_offset);
            return;
        }
        if size <= COPY_INLINE {
            let mut pieces: Vec<(u32, u8)> = Vec::new();
            let mut at = 0u32;
            let mut left = size as u32;
            while left > 0 {
                let (width, load, store) = if left >= 8 {
                    (8, op::I64_LOAD, op::I64_STORE)
                } else if left >= 4 {
                    (4, op::I32_LOAD, op::I32_STORE)
                } else if left >= 2 {
                    (2, op::I32_LOAD16_U, op::I32_STORE16)
                } else {
                    (1, op::I32_LOAD8_U, op::I32_STORE8)
                };
                let to_offset = self.push_base(to);
                let from_offset = self.push_base(from);
                self.f.code.memory(load, from_offset + at);
                pieces.push((to_offset + at, store));
                at += width;
                left -= width;
            }
            let mut n = pieces.len();
            while n > 0 {
                n -= 1;
                self.f.code.memory(pieces[n].1, pieces[n].0);
            }
            return;
        }
        self.push_address(to);
        self.push_address(from);
        self.f.code.i32_const(size as i32);
        self.f.code.memory_copy();
    }

    pub fn load(&mut self, from: Addr, scalar: Scalar) -> Lower<()> {
        let load = match crate::classes::load_op(scalar) {
            Some(load) => load,
            None => return no("a scalar has no load"),
        };
        let offset = self.push_base(from);
        self.f.code.memory(load, offset);
        Ok(())
    }

    pub fn store_op(&mut self, scalar: Scalar) -> Lower<u8> {
        match crate::classes::store_op(scalar) {
            Some(store) => Ok(store),
            None => no("a scalar has no store"),
        }
    }

    pub fn abort(&mut self, kind: i32) {
        self.f.code.i32_const(kind);
        self.f.code.call(IMPORT_ABORT);
        self.f.code.unreachable();
    }

    pub fn message(&mut self, text: &str) -> (u32, u32) {
        let owned = String::from(text);
        match self.messages.get(&owned) {
            Some(found) => return *found,
            None => {}
        }
        let address = self.image.alloc(text.len() as u64, 1);
        self.image.write(address, text.as_bytes());
        let entry = (address, text.len() as u32);
        self.messages.insert(owned, entry);
        entry
    }

    pub fn trap(&mut self, reason: &str) {
        let text = format!("{}: {}", self.f.name, reason);
        let (address, size) = self.message(text.as_str());
        self.f.code.i32_const(address as i32);
        self.f.code.i32_const(size as i32);
        self.f.code.call(IMPORT_TRAP);
        self.f.code.unreachable();
        self.unsupported.push(Unsupported {
            function: self.f.name.clone(),
            reason: String::from(reason),
        });
    }

    pub fn call_slot(&mut self, slot: u32) {
        self.f.code.call(slot + self.import_count);
    }

    pub fn type_of(&mut self, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        self.module.type_index(&FuncType::new(params, results))
    }

    pub fn table_index(&mut self, slot: u32) -> u32 {
        match self.element_of_slot.get(&slot) {
            Some(found) => return *found,
            None => {}
        }
        self.elements.push(slot);
        let index = self.elements.len() as u32;
        self.element_of_slot.insert(slot, index);
        index
    }

    pub fn witness(&mut self, witness: Concrete) -> Option<u32> {
        let mut index = 0;
        while index < self.carried.witnesses.len() {
            if self.carried.witnesses[index] == witness {
                if (index as u32) < self.witness_count {
                    return Some(index as u32);
                }
                return None;
            }
            index += 1;
        }
        self.carried.witnesses.push(witness);
        self.changed = true;
        None
    }

    pub fn witness_address(&mut self, witness: Concrete) -> u32 {
        match self.witness(witness) {
            Some(index) => self.records_base + index * self.record_bytes,
            None => 0,
        }
    }

    pub fn key(&mut self, key: Key) -> Option<u32> {
        let mut index = 0;
        while index < self.carried.keys.len() {
            if self.carried.keys[index] == key {
                if (index as u32) < self.key_count {
                    return Some(index as u32);
                }
                return None;
            }
            index += 1;
        }
        self.carried.keys.push(key);
        self.changed = true;
        None
    }

    pub fn system_import(&mut self, name: &str, arity: u32) -> Option<u32> {
        self.import(name, arity, SHAPE_SYSTEM)
    }

    pub fn import(&mut self, name: &str, arity: u32, shape: u32) -> Option<u32> {
        let mut index = 0;
        while index < self.carried.imports.len() {
            let import = &self.carried.imports[index];
            if import.name.as_str() == name && import.arity == arity && import.shape == shape {
                let number = FIXED_IMPORTS + index as u32;
                let spawn = if self.carried.threaded { 1 } else { 0 };
                if number + spawn < self.import_count {
                    return Some(number);
                }
                return None;
            }
            index += 1;
        }
        self.carried.imports.push(SystemImport {
            name: String::from(name),
            arity,
            shape,
        });
        self.changed = true;
        None
    }
}
