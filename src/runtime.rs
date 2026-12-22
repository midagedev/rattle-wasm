use crate::compiler::{
    CELL_BREAK, CELL_FIRST_REGION, CELL_LOCK, CELL_REGIONS, Compiler, GLOBAL_HEAP, GLOBAL_LIMIT,
    GLOBAL_SP, GLOBAL_TLS, REGION_SLOTS,
};
use crate::wasm::code::{Code, ValType, op};
use crate::wasm::module::FuncType;

const BLOCK_MASK: i64 = 0x1f_ffff;
const PAGE_MASK: i64 = 0xfff;
const NEXT_BLOCK: u32 = 0;
const BLOCK_END: u32 = 4;
const USED_END: u32 = 4;
const MOST_BYTES: i64 = 0x4000_0000;
const LAST_ADDRESS: i64 = 0xffff_0000;
const GROWTH_PAGES: i32 = 1024;

fn wide(count: usize) -> Vec<ValType> {
    let mut types: Vec<ValType> = Vec::new();
    let mut index = 0;
    while index < count {
        types.push(ValType::I64);
        index += 1;
    }
    types
}

impl<'p> Compiler<'p> {
    fn helper(&mut self, name: &str, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        self.module
            .declare_function(name, &FuncType::new(params, results))
    }

    pub fn declare_runtime(&mut self) {
        self.runtime.map_pages = self.helper("rt.map_pages", wide(1), wide(1));
        self.runtime.unmap_pages = self.helper("rt.unmap_pages", wide(2), Vec::new());
        self.runtime.remap_pages = self.helper("rt.remap_pages", wide(3), wide(1));
        let mut three: Vec<ValType> = Vec::new();
        three.push(ValType::I32);
        three.push(ValType::I32);
        three.push(ValType::I32);
        let mut one: Vec<ValType> = Vec::new();
        one.push(ValType::I32);
        self.runtime.compare_bytes = self.helper("rt.compare_bytes", three, one);
        self.runtime.mul_high = self.helper("rt.mul_high", wide(2), wide(1));
        self.runtime.mul_wide = self.helper("rt.mul_wide", wide(4), wide(2));
        self.runtime.shl_wide = self.helper("rt.shl_wide", wide(3), wide(2));
        self.runtime.shr_wide = self.helper("rt.shr_wide", wide(3), wide(2));
        self.runtime.sar_wide = self.helper("rt.sar_wide", wide(3), wide(2));
        self.runtime.divide_wide = self.helper("rt.divide_wide", wide(4), wide(4));
        let mut status: Vec<ValType> = Vec::new();
        status.push(ValType::I32);
        self.runtime.start = self.helper("_start", Vec::new(), status);
        if self.carried.threaded {
            self.declare_threads();
        }
    }

    fn declare_threads(&mut self) {
        self.runtime.map_locked = self.helper("rt.map_pages.locked", wide(1), wide(1));
        self.runtime.unmap_locked = self.helper("rt.unmap_pages.locked", wide(2), Vec::new());
        let mut one: Vec<ValType> = Vec::new();
        one.push(ValType::I32);
        self.runtime.region_take = self.helper("rt.region_take", Vec::new(), one.clone());
        self.runtime.region_give = self.helper("rt.region_give", one.clone(), one.clone());
        self.runtime.spawn = self.helper("rt.spawn", wide(3), one);
        let mut thread: Vec<ValType> = Vec::new();
        thread.push(ValType::I32);
        thread.push(ValType::I64);
        thread.push(ValType::I32);
        thread.push(ValType::I32);
        self.runtime.thread = self.helper("rattle_thread", thread, Vec::new());
        self.runtime.init = self.helper("rattle_init", Vec::new(), Vec::new());
    }

    pub fn define_runtime(&mut self, main: u32) {
        if self.carried.threaded {
            self.define_map_pages(self.runtime.map_locked);
            self.define_unmap_pages(self.runtime.unmap_locked);
            self.define_locked();
            self.define_regions();
            self.define_spawn();
            self.define_thread();
        } else {
            self.define_map_pages(self.runtime.map_pages);
            self.define_unmap_pages(self.runtime.unmap_pages);
        }
        self.define_remap_pages();
        self.define_compare_bytes();
        self.define_mul_high();
        self.define_mul_wide();
        self.define_shifts();
        self.define_divide_wide();
        let mut code = Code::new();
        code.call(main + self.import_count);
        self.module.define_function(self.runtime.start, Vec::new(), code);
    }

    fn lock(&self, c: &mut Code) {
        let at = (self.cells + CELL_LOCK) as i32;
        c.loop_();
        c.i32_const(at);
        c.i32_const(0);
        c.i32_const(1);
        c.atomic(op::FE_COMPARE_EXCHANGE, 2);
        c.if_();
        c.i32_const(at);
        c.i32_const(1);
        c.i64_const(-1);
        c.atomic(op::FE_WAIT32, 2);
        c.drop_();
        c.br(1);
        c.end();
        c.end();
    }

    fn unlock(&self, c: &mut Code) {
        let at = (self.cells + CELL_LOCK) as i32;
        c.i32_const(at);
        c.i32_const(0);
        c.atomic(op::FE_STORE, 2);
        c.i32_const(at);
        c.i32_const(1);
        c.atomic(op::FE_NOTIFY, 2);
        c.drop_();
    }

    fn load_break(&self, c: &mut Code) {
        c.i32_const((self.cells + CELL_BREAK) as i32);
        c.memory(op::I32_LOAD, 0);
        c.global_set(GLOBAL_HEAP);
    }

    fn see_growth(&self, c: &mut Code) {
        c.i32_const(0);
        c.memory_grow();
        c.drop_();
    }

    fn store_break(&self, c: &mut Code) {
        c.i32_const((self.cells + CELL_BREAK) as i32);
        c.global_get(GLOBAL_HEAP);
        c.memory(op::I32_STORE, 0);
    }

    fn define_locked(&mut self) {
        let mut c = Code::new();
        self.lock(&mut c);
        self.see_growth(&mut c);
        self.load_break(&mut c);
        c.local_get(0);
        self.call_helper(&mut c, self.runtime.map_locked);
        self.store_break(&mut c);
        self.unlock(&mut c);
        self.module.define_function(self.runtime.map_pages, Vec::new(), c);

        let mut c = Code::new();
        self.lock(&mut c);
        self.see_growth(&mut c);
        self.load_break(&mut c);
        c.local_get(0);
        c.local_get(1);
        self.call_helper(&mut c, self.runtime.unmap_locked);
        self.store_break(&mut c);
        self.unlock(&mut c);
        self.module.define_function(self.runtime.unmap_pages, Vec::new(), c);
    }

    fn define_regions(&mut self) {
        let count = (self.cells + CELL_REGIONS) as i32;
        let first = (self.cells + CELL_FIRST_REGION) as i32;
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let mut c = Code::new();
        let region = 0;
        let held = 1;
        self.lock(&mut c);
        c.i32_const(count);
        c.memory(op::I32_LOAD, 0);
        c.local_tee(held);
        c.if_();
        c.local_get(held);
        c.i32_const(1);
        c.op(op::I32_SUB);
        c.local_set(held);
        c.i32_const(count);
        c.local_get(held);
        c.memory(op::I32_STORE, 0);
        c.local_get(held);
        c.i32_const(2);
        c.op(op::I32_SHL);
        c.memory(op::I32_LOAD, first as u32);
        c.local_set(region);
        c.end();
        self.unlock(&mut c);
        c.local_get(region);
        self.module.define_function(self.runtime.region_take, locals, c);

        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let mut c = Code::new();
        let held = 1;
        let kept = 2;
        self.lock(&mut c);
        c.i32_const(count);
        c.memory(op::I32_LOAD, 0);
        c.local_tee(held);
        c.i32_const(REGION_SLOTS as i32);
        c.op(op::I32_LT_U);
        c.if_();
        c.local_get(held);
        c.i32_const(2);
        c.op(op::I32_SHL);
        c.local_get(0);
        c.memory(op::I32_STORE, first as u32);
        c.i32_const(count);
        c.local_get(held);
        c.i32_const(1);
        c.op(op::I32_ADD);
        c.memory(op::I32_STORE, 0);
        c.i32_const(1);
        c.local_set(kept);
        c.end();
        self.unlock(&mut c);
        c.local_get(kept);
        self.module.define_function(self.runtime.region_give, locals, c);
    }

    fn tls_room(&self) -> u32 {
        (self.tls_bytes + 15) / 16 * 16
    }

    fn usual_region(&self) -> u32 {
        (self.options.thread_stack_bytes + self.tls_room() + 0xffff) / 0x10000 * 0x10000
    }

    fn define_spawn(&mut self) {
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let region = 3;
        let bytes = 4;
        let mut c = Code::new();
        c.local_get(2);
        c.op(op::I64_EQZ);
        c.if_();
        c.i32_const(self.usual_region() as i32);
        c.local_set(bytes);
        self.call_helper(&mut c, self.runtime.region_take);
        c.local_set(region);
        c.else_();
        c.local_get(2);
        c.i64_const(MOST_BYTES);
        c.op(op::I64_GT_U);
        c.if_();
        c.i32_const(0);
        c.return_();
        c.end();
        c.local_get(2);
        c.i64_const(self.tls_room() as i64 + 0xffff);
        c.op(op::I64_ADD);
        c.i64_const(!0xffff);
        c.op(op::I64_AND);
        c.op(op::I32_WRAP_I64);
        c.local_set(bytes);
        c.end();
        c.local_get(region);
        c.op(op::I32_EQZ);
        c.if_();
        c.local_get(bytes);
        c.op(op::I64_EXTEND_I32_U);
        self.call_helper(&mut c, self.runtime.map_pages);
        c.op(op::I32_WRAP_I64);
        c.local_tee(region);
        c.op(op::I32_EQZ);
        c.if_();
        c.i32_const(0);
        c.return_();
        c.end();
        c.end();
        c.local_get(0);
        c.op(op::I32_WRAP_I64);
        c.local_get(1);
        c.local_get(region);
        c.local_get(bytes);
        c.call(self.import_count - 1);
        c.if_();
        c.i32_const(1);
        c.return_();
        c.end();
        c.local_get(region);
        c.op(op::I64_EXTEND_I32_U);
        c.local_get(bytes);
        c.op(op::I64_EXTEND_I32_U);
        self.call_helper(&mut c, self.runtime.unmap_pages);
        c.i32_const(0);
        self.module.define_function(self.runtime.spawn, locals, c);
    }

    fn define_thread(&mut self) {
        let mut entry: Vec<ValType> = Vec::new();
        entry.push(ValType::I64);
        let type_index = self.module.type_index(&FuncType::new(entry, Vec::new()));
        let room = self.tls_room() as i32;
        let mut c = Code::new();
        c.local_get(2);
        c.global_set(GLOBAL_TLS);
        c.local_get(2);
        c.i32_const(room);
        c.op(op::I32_ADD);
        c.global_set(GLOBAL_LIMIT);
        c.local_get(2);
        c.local_get(3);
        c.op(op::I32_ADD);
        c.global_set(GLOBAL_SP);
        c.local_get(1);
        c.local_get(0);
        c.call_indirect(type_index);
        c.local_get(2);
        c.i32_const(0);
        c.i32_const(room);
        c.memory_fill();
        c.local_get(3);
        c.i32_const(self.usual_region() as i32);
        c.op(op::I32_EQ);
        c.if_();
        c.local_get(2);
        self.call_helper(&mut c, self.runtime.region_give);
        c.if_();
        c.return_();
        c.end();
        c.end();
        c.local_get(2);
        c.op(op::I64_EXTEND_I32_U);
        c.local_get(3);
        c.op(op::I64_EXTEND_I32_U);
        self.call_helper(&mut c, self.runtime.unmap_pages);
        self.module.define_function(self.runtime.thread, Vec::new(), c);
    }

    pub fn define_init(&mut self, pages: u32, pieces: &Vec<(u32, u32)>) {
        let mut c = Code::new();
        c.i32_const(pages as i32);
        c.memory_size();
        c.op(op::I32_GT_U);
        c.if_();
        c.i32_const(pages as i32);
        c.memory_size();
        c.op(op::I32_SUB);
        c.memory_grow();
        c.drop_();
        c.end();
        let mut index = 0;
        while index < pieces.len() {
            c.i32_const(pieces[index].0 as i32);
            c.i32_const(0);
            c.i32_const(pieces[index].1 as i32);
            c.memory_init(index as u32);
            c.data_drop(index as u32);
            index += 1;
        }
        self.module.define_function(self.runtime.init, Vec::new(), c);
    }

    fn place_block(&self, c: &mut Code, start: u32, end: u32) {
        c.op(op::I64_EXTEND_I32_U);
        c.i64_const(BLOCK_MASK);
        c.op(op::I64_ADD);
        c.i64_const(!BLOCK_MASK);
        c.op(op::I64_AND);
        c.local_tee(start);
        c.local_get(0);
        c.op(op::I64_ADD);
        c.local_set(end);
    }

    fn define_map_pages(&mut self, slot: u32) {
        let mut c = Code::new();
        let start = 1;
        let end = 2;
        let link = 3;
        let block = 4;
        let next = 5;
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I64);
        locals.push(ValType::I64);
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        c.local_get(0);
        c.op(op::I64_EQZ);
        c.local_get(0);
        c.i64_const(MOST_BYTES);
        c.op(op::I64_GT_U);
        c.op(op::I32_OR);
        c.if_();
        c.i64_const(0);
        c.return_();
        c.end();
        c.local_get(0);
        c.i64_const(PAGE_MASK);
        c.op(op::I64_ADD);
        c.i64_const(!PAGE_MASK);
        c.op(op::I64_AND);
        c.local_set(0);
        c.i32_const(self.free_list as i32);
        c.local_set(link);
        c.loop_();
        c.local_get(link);
        c.memory(op::I32_LOAD, NEXT_BLOCK);
        c.local_tee(block);
        c.if_();
        c.local_get(block);
        self.place_block(&mut c, start, end);
        c.local_get(end);
        c.local_get(block);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.op(op::I64_EXTEND_I32_U);
        c.op(op::I64_GT_U);
        c.if_();
        c.local_get(block);
        c.local_set(link);
        c.br(2);
        c.end();
        c.local_get(block);
        c.memory(op::I32_LOAD, NEXT_BLOCK);
        c.local_set(next);
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.local_get(block);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.op(op::I32_LT_U);
        c.if_();
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.local_get(next);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.local_get(block);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.memory(op::I32_STORE, BLOCK_END);
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.local_set(next);
        c.end();
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.local_get(block);
        c.op(op::I32_GT_U);
        c.if_();
        c.local_get(block);
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.memory(op::I32_STORE, BLOCK_END);
        c.local_get(block);
        c.local_set(link);
        c.end();
        c.local_get(link);
        c.local_get(next);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.i32_const(0);
        c.local_get(0);
        c.op(op::I32_WRAP_I64);
        c.memory_fill();
        c.local_get(start);
        c.return_();
        c.end();
        c.end();
        c.global_get(GLOBAL_HEAP);
        self.place_block(&mut c, start, end);
        c.local_get(end);
        c.i64_const(LAST_ADDRESS);
        c.op(op::I64_GT_U);
        c.if_();
        c.i64_const(0);
        c.return_();
        c.end();
        self.pages_missing(&mut c, end);
        c.i32_const(0);
        c.op(op::I32_GT_S);
        c.if_();
        c.block();
        if self.carried.threaded {
            self.pages_missing(&mut c, end);
            c.i32_const(GROWTH_PAGES);
            c.op(op::I32_LT_U);
            c.if_();
            c.i32_const(GROWTH_PAGES);
            c.memory_grow();
            c.i32_const(-1);
            c.op(op::I32_NE);
            c.br_if(1);
            c.end();
        }
        self.pages_missing(&mut c, end);
        c.memory_grow();
        c.i32_const(-1);
        c.op(op::I32_EQ);
        c.if_();
        c.i64_const(0);
        c.return_();
        c.end();
        c.end();
        c.end();
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.global_get(GLOBAL_HEAP);
        c.op(op::I32_GT_U);
        c.if_();
        c.global_get(GLOBAL_HEAP);
        c.i32_const(0);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.global_get(GLOBAL_HEAP);
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.memory(op::I32_STORE, BLOCK_END);
        c.local_get(link);
        c.global_get(GLOBAL_HEAP);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.end();
        c.i32_const(self.free_list as i32);
        c.memory(op::I32_LOAD, USED_END);
        c.local_set(block);
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.local_tee(next);
        c.local_get(block);
        c.op(op::I32_GT_U);
        c.if_();
        c.i32_const(self.free_list as i32);
        c.local_get(next);
        c.memory(op::I32_STORE, USED_END);
        c.else_();
        c.local_get(next);
        c.local_set(block);
        c.end();
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.local_get(block);
        c.op(op::I32_LT_U);
        c.if_();
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.i32_const(0);
        c.local_get(block);
        c.local_get(start);
        c.op(op::I32_WRAP_I64);
        c.op(op::I32_SUB);
        c.memory_fill();
        c.end();
        c.local_get(end);
        c.op(op::I32_WRAP_I64);
        c.global_set(GLOBAL_HEAP);
        c.local_get(start);
        self.module.define_function(slot, locals, c);
    }

    fn pages_missing(&self, c: &mut Code, end: u32) {
        c.local_get(end);
        c.i64_const(0xffff);
        c.op(op::I64_ADD);
        c.i64_const(16);
        c.op(op::I64_SHR_U);
        c.op(op::I32_WRAP_I64);
        c.memory_size();
        c.op(op::I32_SUB);
    }

    fn define_unmap_pages(&mut self, slot: u32) {
        let mut c = Code::new();
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let start = 2;
        let end = 3;
        let link = 4;
        let next = 5;
        c.local_get(1);
        c.op(op::I64_EQZ);
        c.if_();
        c.return_();
        c.end();
        c.local_get(0);
        c.op(op::I32_WRAP_I64);
        c.local_set(start);
        c.local_get(0);
        c.local_get(1);
        c.op(op::I64_ADD);
        c.i64_const(PAGE_MASK);
        c.op(op::I64_ADD);
        c.i64_const(!PAGE_MASK);
        c.op(op::I64_AND);
        c.op(op::I32_WRAP_I64);
        c.local_set(end);
        c.i32_const(self.free_list as i32);
        c.local_set(link);
        c.loop_();
        c.local_get(link);
        c.memory(op::I32_LOAD, NEXT_BLOCK);
        c.local_tee(next);
        c.if_();
        c.local_get(next);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.local_get(start);
        c.op(op::I32_LT_U);
        c.if_();
        c.local_get(next);
        c.local_set(link);
        c.br(2);
        c.end();
        c.local_get(next);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.local_get(start);
        c.op(op::I32_EQ);
        c.if_();
        c.local_get(next);
        c.local_tee(start);
        c.memory(op::I32_LOAD, NEXT_BLOCK);
        c.local_set(next);
        c.end();
        c.end();
        c.end();
        c.local_get(next);
        c.local_get(end);
        c.op(op::I32_EQ);
        c.if_();
        c.local_get(next);
        c.memory(op::I32_LOAD, BLOCK_END);
        c.local_set(end);
        c.local_get(next);
        c.memory(op::I32_LOAD, NEXT_BLOCK);
        c.local_set(next);
        c.end();
        c.local_get(end);
        c.global_get(GLOBAL_HEAP);
        c.op(op::I32_EQ);
        c.if_();
        c.local_get(link);
        c.i32_const(0);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.local_get(start);
        c.global_set(GLOBAL_HEAP);
        c.else_();
        c.local_get(start);
        c.local_get(next);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.local_get(start);
        c.local_get(end);
        c.memory(op::I32_STORE, BLOCK_END);
        c.local_get(link);
        c.local_get(start);
        c.memory(op::I32_STORE, NEXT_BLOCK);
        c.end();
        self.module.define_function(slot, locals, c);
    }

    fn define_remap_pages(&mut self) {
        let mut c = Code::new();
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I64);
        let moved = 3;
        c.local_get(2);
        self.call_helper(&mut c, self.runtime.map_pages);
        c.local_tee(moved);
        c.op(op::I64_EQZ);
        c.if_();
        c.i64_const(0);
        c.return_();
        c.end();
        c.local_get(moved);
        c.op(op::I32_WRAP_I64);
        c.local_get(0);
        c.op(op::I32_WRAP_I64);
        c.local_get(1);
        c.local_get(2);
        c.local_get(1);
        c.local_get(2);
        c.op(op::I64_LT_U);
        c.select();
        c.op(op::I32_WRAP_I64);
        c.memory_copy();
        c.local_get(0);
        c.local_get(1);
        self.call_helper(&mut c, self.runtime.unmap_pages);
        c.local_get(moved);
        self.module.define_function(self.runtime.remap_pages, locals, c);
    }

    fn call_helper(&self, code: &mut Code, slot: u32) {
        code.call(slot + self.import_count);
    }

    fn define_compare_bytes(&mut self) {
        let mut c = Code::new();
        let mut locals: Vec<ValType> = Vec::new();
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let x = 3;
        let y = 4;
        c.block();
        c.loop_();
        c.local_get(2);
        c.op(op::I32_EQZ);
        c.br_if(1);
        c.local_get(0);
        c.memory(op::I32_LOAD8_U, 0);
        c.local_tee(x);
        c.local_get(1);
        c.memory(op::I32_LOAD8_U, 0);
        c.local_tee(y);
        c.op(op::I32_NE);
        c.if_();
        c.local_get(x);
        c.local_get(y);
        c.op(op::I32_GT_U);
        c.local_get(x);
        c.local_get(y);
        c.op(op::I32_LT_U);
        c.op(op::I32_SUB);
        c.return_();
        c.end();
        c.local_get(0);
        c.i32_const(1);
        c.op(op::I32_ADD);
        c.local_set(0);
        c.local_get(1);
        c.i32_const(1);
        c.op(op::I32_ADD);
        c.local_set(1);
        c.local_get(2);
        c.i32_const(1);
        c.op(op::I32_SUB);
        c.local_set(2);
        c.br(0);
        c.end();
        c.end();
        c.i32_const(0);
        self.module.define_function(self.runtime.compare_bytes, locals, c);
    }

    fn define_mul_high(&mut self) {
        let mut c = Code::new();
        let locals = wide(6);
        let a0 = 2;
        let a1 = 3;
        let b0 = 4;
        let b1 = 5;
        let t = 6;
        let w1 = 7;
        let mask: i64 = 0xffff_ffff;
        c.local_get(0);
        c.i64_const(mask);
        c.op(op::I64_AND);
        c.local_set(a0);
        c.local_get(0);
        c.i64_const(32);
        c.op(op::I64_SHR_U);
        c.local_set(a1);
        c.local_get(1);
        c.i64_const(mask);
        c.op(op::I64_AND);
        c.local_set(b0);
        c.local_get(1);
        c.i64_const(32);
        c.op(op::I64_SHR_U);
        c.local_set(b1);
        c.local_get(a1);
        c.local_get(b0);
        c.op(op::I64_MUL);
        c.local_get(a0);
        c.local_get(b0);
        c.op(op::I64_MUL);
        c.i64_const(32);
        c.op(op::I64_SHR_U);
        c.op(op::I64_ADD);
        c.local_set(t);
        c.local_get(a0);
        c.local_get(b1);
        c.op(op::I64_MUL);
        c.local_get(t);
        c.i64_const(mask);
        c.op(op::I64_AND);
        c.op(op::I64_ADD);
        c.local_set(w1);
        c.local_get(a1);
        c.local_get(b1);
        c.op(op::I64_MUL);
        c.local_get(t);
        c.i64_const(32);
        c.op(op::I64_SHR_U);
        c.op(op::I64_ADD);
        c.local_get(w1);
        c.i64_const(32);
        c.op(op::I64_SHR_U);
        c.op(op::I64_ADD);
        self.module.define_function(self.runtime.mul_high, locals, c);
    }

    fn define_mul_wide(&mut self) {
        let mut c = Code::new();
        c.local_get(0);
        c.local_get(2);
        c.op(op::I64_MUL);
        c.local_get(0);
        c.local_get(2);
        self.call_helper(&mut c, self.runtime.mul_high);
        c.local_get(0);
        c.local_get(3);
        c.op(op::I64_MUL);
        c.op(op::I64_ADD);
        c.local_get(1);
        c.local_get(2);
        c.op(op::I64_MUL);
        c.op(op::I64_ADD);
        self.module.define_function(self.runtime.mul_wide, Vec::new(), c);
    }

    fn define_shifts(&mut self) {
        let mut c = Code::new();
        c.local_get(2);
        c.i64_const(64);
        c.op(op::I64_GE_U);
        c.if_();
        c.i64_const(0);
        c.local_get(0);
        c.local_get(2);
        c.i64_const(64);
        c.op(op::I64_SUB);
        c.op(op::I64_SHL);
        c.return_();
        c.end();
        c.local_get(0);
        c.local_get(2);
        c.op(op::I64_SHL);
        c.local_get(1);
        c.local_get(2);
        c.op(op::I64_SHL);
        c.local_get(0);
        c.i64_const(1);
        c.op(op::I64_SHR_U);
        c.i64_const(63);
        c.local_get(2);
        c.op(op::I64_SUB);
        c.op(op::I64_SHR_U);
        c.op(op::I64_OR);
        self.module.define_function(self.runtime.shl_wide, Vec::new(), c);

        let mut signed = 0;
        while signed < 2 {
            let is_signed = signed == 1;
            let shift = if is_signed { op::I64_SHR_S } else { op::I64_SHR_U };
            let mut c = Code::new();
            c.local_get(2);
            c.i64_const(64);
            c.op(op::I64_GE_U);
            c.if_();
            c.local_get(1);
            c.local_get(2);
            c.i64_const(64);
            c.op(op::I64_SUB);
            c.op(shift);
            if is_signed {
                c.local_get(1);
                c.i64_const(63);
                c.op(op::I64_SHR_S);
            } else {
                c.i64_const(0);
            }
            c.return_();
            c.end();
            c.local_get(0);
            c.local_get(2);
            c.op(op::I64_SHR_U);
            c.local_get(1);
            c.i64_const(1);
            c.op(op::I64_SHL);
            c.i64_const(63);
            c.local_get(2);
            c.op(op::I64_SUB);
            c.op(op::I64_SHL);
            c.op(op::I64_OR);
            c.local_get(1);
            c.local_get(2);
            c.op(shift);
            let slot = if is_signed { self.runtime.sar_wide } else { self.runtime.shr_wide };
            self.module.define_function(slot, Vec::new(), c);
            signed += 1;
        }
    }

    fn define_divide_wide(&mut self) {
        let mut c = Code::new();
        let mut locals = wide(4);
        locals.push(ValType::I32);
        locals.push(ValType::I32);
        let q0 = 4;
        let q1 = 5;
        let r0 = 6;
        let r1 = 7;
        let left = 8;
        let top = 9;
        c.local_get(2);
        c.local_get(3);
        c.op(op::I64_OR);
        c.op(op::I64_EQZ);
        c.if_();
        c.unreachable();
        c.end();
        c.local_get(1);
        c.local_get(3);
        c.op(op::I64_OR);
        c.op(op::I64_EQZ);
        c.if_();
        c.local_get(0);
        c.local_get(2);
        c.op(op::I64_DIV_U);
        c.i64_const(0);
        c.local_get(0);
        c.local_get(2);
        c.op(op::I64_REM_U);
        c.i64_const(0);
        c.return_();
        c.end();
        c.i32_const(128);
        c.local_set(left);
        c.loop_();
        c.local_get(r1);
        c.i64_const(63);
        c.op(op::I64_SHR_U);
        c.op(op::I32_WRAP_I64);
        c.local_set(top);
        c.local_get(r1);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_get(r0);
        c.i64_const(63);
        c.op(op::I64_SHR_U);
        c.op(op::I64_OR);
        c.local_set(r1);
        c.local_get(r0);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_get(1);
        c.i64_const(63);
        c.op(op::I64_SHR_U);
        c.op(op::I64_OR);
        c.local_set(r0);
        c.local_get(1);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_get(0);
        c.i64_const(63);
        c.op(op::I64_SHR_U);
        c.op(op::I64_OR);
        c.local_set(1);
        c.local_get(0);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_set(0);
        c.local_get(q1);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_get(q0);
        c.i64_const(63);
        c.op(op::I64_SHR_U);
        c.op(op::I64_OR);
        c.local_set(q1);
        c.local_get(q0);
        c.i64_const(1);
        c.op(op::I64_SHL);
        c.local_set(q0);
        c.local_get(top);
        c.local_get(r1);
        c.local_get(3);
        c.op(op::I64_GT_U);
        c.op(op::I32_OR);
        c.local_get(r1);
        c.local_get(3);
        c.op(op::I64_EQ);
        c.local_get(r0);
        c.local_get(2);
        c.op(op::I64_GE_U);
        c.op(op::I32_AND);
        c.op(op::I32_OR);
        c.if_();
        c.local_get(r1);
        c.local_get(3);
        c.op(op::I64_SUB);
        c.local_get(r0);
        c.local_get(2);
        c.op(op::I64_LT_U);
        c.op(op::I64_EXTEND_I32_U);
        c.op(op::I64_SUB);
        c.local_set(r1);
        c.local_get(r0);
        c.local_get(2);
        c.op(op::I64_SUB);
        c.local_set(r0);
        c.local_get(q0);
        c.i64_const(1);
        c.op(op::I64_OR);
        c.local_set(q0);
        c.end();
        c.local_get(left);
        c.i32_const(1);
        c.op(op::I32_SUB);
        c.local_tee(left);
        c.br_if(0);
        c.end();
        c.local_get(q0);
        c.local_get(q1);
        c.local_get(r0);
        c.local_get(r1);
        self.module.define_function(self.runtime.divide_wide, locals, c);
    }
}
