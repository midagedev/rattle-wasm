use crate::classes::Class;
use crate::compiler::{Compiler, Lower, no};
use crate::statement::Written;
use base::ItemId;
use layout::{Concrete, Environment, View};
use mir::{Constant, Generics, Operand};

impl<'p> Compiler<'p> {
    pub fn static_address(&mut self, id: ItemId) -> Lower<u32> {
        match self.statics.get(&id) {
            Some(address) => return Ok(*address),
            None => {}
        }
        if id == ItemId::input_bounds() {
            return Ok(self.inputs());
        }
        let found = match self.program.find_static(id) {
            Some(found) => found,
            None => return Err(format!("no static {}", self.program.item_name(id))),
        };
        let generics = Generics {
            parameter_count: 0,
            terms: found.terms.clone(),
        };
        let env = match self.types.instantiate(&generics, &[]) {
            Ok(env) => env,
            Err(_) => return no("a static's terms have no values"),
        };
        let ty = match env.resolve(found.ty) {
            Ok(ty) => ty,
            Err(_) => return no("a static's type has no value"),
        };
        let info = self.info(ty)?;
        let address = self.image.alloc(info.size, info.align);
        self.statics.insert(id, address);
        match self.write_constant(address, &found.initial, &env) {
            Ok(()) => Ok(address),
            Err(reason) => {
                self.forget_statics(address);
                Err(reason)
            }
        }
    }

    fn forget_statics(&mut self, first: u32) {
        let mut forgotten: Vec<ItemId> = Vec::new();
        for id in self.statics.keys() {
            match self.statics.get(id) {
                Some(address) => {
                    if *address >= first {
                        forgotten.push(*id);
                    }
                }
                None => {}
            }
        }
        for id in forgotten.iter() {
            self.statics.remove(id);
        }
    }

    pub fn fix_constants(&mut self, parameters: usize, written: &Written) {
        let count = self.f.locals.len();
        let mut fixed: Vec<u32> = Vec::new();
        let mut writes: Vec<u32> = Vec::new();
        let mut pointers: Vec<Option<ItemId>> = Vec::new();
        while fixed.len() < count {
            fixed.push(0);
            writes.push(0);
            pointers.push(None);
        }
        for target in written.targets.iter() {
            let local = *target as usize;
            if local < count {
                writes[local] += 1;
            }
        }
        for found in written.pointers.iter() {
            let local = found.0 as usize;
            if local >= parameters && local < count && writes[local] == 1 {
                pointers[local] = Some(found.1);
            }
        }
        for built in written.built.iter() {
            let local = built.0 as usize;
            if local < parameters || local >= count || writes[local] != 1 {
                continue;
            }
            let slot = self.f.locals[local];
            if slot.class != Class::Memory || slot.parts != 0 {
                continue;
            }
            match self.built_constant(slot.ty, built.1, &built.2, &pointers) {
                Ok(address) => fixed[local] = address,
                Err(_) => {}
            }
        }
        self.f.fixed = fixed;
    }

    fn built_constant(
        &mut self,
        ty: Concrete,
        variant: u32,
        sources: &Vec<Operand>,
        pointers: &Vec<Option<ItemId>>,
    ) -> Lower<u32> {
        let mut fields: Vec<(u32, u64, u128)> = Vec::new();
        for source in sources.iter() {
            let (offset, field) = self.field(ty, variant, fields.len() as u64)?;
            let info = self.info(field)?;
            let bits = match *source {
                Operand::Constant(_, bits) => bits as u128,
                Operand::WideConstant(_, bits) => bits,
                Operand::Copy(local) => {
                    let position = local as usize;
                    let pointer = if position < pointers.len() { pointers[position] } else { None };
                    match pointer {
                        Some(id) => self.static_address(id)? as u128,
                        None => return no("a field is not a constant"),
                    }
                }
            };
            if bits != 0 && info.class == Class::Memory && !self.is_wide_type(field) {
                return no("an aggregate constant has bits");
            }
            fields.push((offset as u32, info.size, bits));
        }
        let info = self.info(ty)?;
        let mark = self.image.bytes.len();
        let address = self.image.alloc(info.size, info.align);
        for field in fields.iter() {
            self.image.write_number(address + field.0, field.1, field.2);
        }
        self.write_constant_tag(address, ty, variant)?;
        let mut bytes: Vec<u8> = Vec::new();
        let mut at = (address - self.image.base) as usize;
        while at < self.image.bytes.len() {
            bytes.push(self.image.bytes[at]);
            at += 1;
        }
        match self.constants.get(&bytes) {
            Some(known) => {
                self.image.bytes.truncate(mark);
                return Ok(*known);
            }
            None => {}
        }
        self.constants.insert(bytes, address);
        Ok(address)
    }

    fn inputs(&mut self) -> u32 {
        let bytes = self.image.alloc(8, 8);
        let nulls = self.image.alloc(16, 8);
        let bounds = self.image.alloc(48, 8);
        self.image.write_u64(bounds, bytes as u64);
        self.image.write_u64(bounds + 8, bytes as u64);
        self.image.write_u64(bounds + 16, bytes as u64);
        self.image.write_u64(bounds + 24, nulls as u64);
        self.image.write_u64(bounds + 32, nulls as u64 + 8);
        self.image.write_u64(bounds + 40, nulls as u64 + 16);
        self.statics.insert(ItemId::input_bounds(), bounds);
        self.statics.insert(ItemId::input_bytes(), bytes);
        self.statics.insert(ItemId::input_pointers(), nulls);
        bounds
    }

    pub fn thread_local_address(&mut self, id: ItemId) -> Lower<u32> {
        match self.thread_locals.get(&id) {
            Some(address) => return Ok(*address),
            None => {}
        }
        let found = match self.types.declaration(id) {
            Some(mir::Declaration::ThreadLocal(found)) => found,
            _ => return Err(format!("no thread-local {}", self.program.item_name(id))),
        };
        let generics = Generics {
            parameter_count: 0,
            terms: found.terms.clone(),
        };
        let env = match self.types.instantiate(&generics, &[]) {
            Ok(env) => env,
            Err(_) => return no("a thread-local's terms have no values"),
        };
        let ty = match env.resolve(found.ty) {
            Ok(ty) => ty,
            Err(_) => return no("a thread-local's type has no value"),
        };
        let info = self.info(ty)?;
        if !self.carried.threaded {
            let address = self.image.alloc(info.size, info.align);
            self.thread_locals.insert(id, address);
            return Ok(address);
        }
        let align = if info.align == 0 { 1 } else { info.align as u32 };
        if align > self.tls_align {
            self.tls_align = align;
        }
        let offset = (self.tls_bytes + align - 1) / align * align;
        self.tls_bytes = offset + info.size as u32;
        self.thread_locals.insert(id, offset);
        Ok(offset)
    }

    fn write_constant(&mut self, address: u32, constant: &Constant<'_>, env: &Environment) -> Lower<()> {
        match constant {
            Constant::Scalar(ty, bits) => {
                let concrete = match env.resolve(*ty) {
                    Ok(concrete) => concrete,
                    Err(_) => return no("a constant's type has no value"),
                };
                let info = self.info(concrete)?;
                if info.class == Class::Zero {
                    return Ok(());
                }
                if info.class == Class::Memory && !self.is_wide_type(concrete) {
                    if *bits != 0 {
                        return no("an aggregate constant has bits");
                    }
                    return Ok(());
                }
                self.image.write_number(address, info.size, *bits);
                Ok(())
            }
            Constant::Aggregate(ty, variant, fields) => {
                let concrete = match env.resolve(*ty) {
                    Ok(concrete) => concrete,
                    Err(_) => return no("a constant's type has no value"),
                };
                let info = self.info(concrete)?;
                if info.class == Class::Zero {
                    return Ok(());
                }
                match fields.as_bytes() {
                    Some(bytes) => {
                        let is_array = matches!(self.types.view(concrete), View::Array(_, _));
                        if is_array && bytes.len() > 0 {
                            let (first, _) = self.field(concrete, *variant, 0)?;
                            self.image.write(address + first as u32, bytes);
                        } else {
                            let mut index = 0;
                            while index < bytes.len() {
                                let (offset, _) = self.field(concrete, *variant, index as u64)?;
                                self.image.write(address + offset as u32, &[bytes[index]]);
                                index += 1;
                            }
                        }
                    }
                    None => {
                        let mut index: u64 = 0;
                        for field in fields.clone() {
                            let (offset, _) = self.field(concrete, *variant, index)?;
                            self.write_constant(address + offset as u32, &field, env)?;
                            index += 1;
                        }
                    }
                }
                self.write_constant_tag(address, concrete, *variant)
            }
            Constant::Function(id, terms) => {
                let mut args: Vec<Concrete> = Vec::new();
                for term in terms.clone() {
                    match env.lookup(term) {
                        Ok(found) => args.push(found),
                        Err(_) => return no("a constant function's argument has no value"),
                    }
                }
                let slot = self.instance(*id, args)?;
                let index = self.table_index(slot);
                self.image.write_u64(address, index as u64);
                Ok(())
            }
            Constant::Table(term) => {
                let concrete = match env.lookup(*term) {
                    Ok(found) => found,
                    Err(_) => return no("a constant table has no value"),
                };
                let record = self.witness_address(concrete);
                self.image.write_u64(address, record as u64);
                Ok(())
            }
            Constant::Static(id, offset) => {
                let other = self.static_address(*id)?;
                self.image.write_u64(address, other as u64 + *offset);
                Ok(())
            }
            Constant::Repeat(ty, count, repeated) => {
                let concrete = match env.resolve(*ty) {
                    Ok(concrete) => concrete,
                    Err(_) => return no("a constant's type has no value"),
                };
                let info = self.info(concrete)?;
                if info.class == Class::Zero || *count == 0 {
                    return Ok(());
                }
                let element = match self.types.view(concrete) {
                    View::Array(element, _) => element,
                    _ => return no("a repeated constant that is not an array"),
                };
                let size = self.info(element)?.size;
                if size == 0 {
                    return Ok(());
                }
                let value = repeated.get();
                self.write_constant(address, &value, env)?;
                let start = (address - self.image.base) as usize;
                let size = size as usize;
                let mut is_zero = true;
                let mut position = 0;
                while position < size {
                    if self.image.bytes[start + position] != 0 {
                        is_zero = false;
                    }
                    position += 1;
                }
                if is_zero {
                    return Ok(());
                }
                let mut index: u64 = 1;
                while index < *count {
                    let at = start + (index as usize) * size;
                    position = 0;
                    while position < size {
                        self.image.bytes[at + position] = self.image.bytes[start + position];
                        position += 1;
                    }
                    index += 1;
                }
                Ok(())
            }
        }
    }

    fn write_constant_tag(&mut self, address: u32, ty: Concrete, variant: u32) -> Lower<()> {
        let found = match self.types.try_shape(ty) {
            Some(shape) => match shape.tag_of_variant(variant) {
                Some(number) => Some((number, shape.tag().offset(), shape.tag().size())),
                None => None,
            },
            None => None,
        };
        match found {
            Some((number, offset, size)) => {
                self.image.write_number(address + offset as u32, size, number as u128);
                Ok(())
            }
            None => Ok(()),
        }
    }
}
