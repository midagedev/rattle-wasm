use crate::classes::{Class, Scalar, int_width, is_signed, is_wide};
use crate::compiler::{Addr, Compiler, Lower, no};
use crate::wasm::code::{ValType, op};
use layout::Concrete;
use mir::Operand;

impl<'p> Compiler<'p> {
    pub fn operand_type(&self, operand: Operand) -> Lower<Concrete> {
        match operand {
            Operand::Copy(local) => Ok(self.slot(local)?.ty),
            Operand::Constant(ty, _) => self.resolve(ty),
            Operand::WideConstant(ty, _) => self.resolve(ty),
        }
    }

    pub fn operand_class(&mut self, operand: Operand) -> Lower<Class> {
        let ty = self.operand_type(operand)?;
        Ok(self.info(ty)?.class)
    }

    pub fn push(&mut self, operand: Operand) -> Lower<Class> {
        match operand {
            Operand::Copy(local) => {
                let slot = self.slot(local)?;
                match slot.class {
                    Class::Zero => {}
                    Class::Memory => return no("a value in memory is read as a scalar"),
                    _ => self.f.code.local_get(slot.index),
                }
                Ok(slot.class)
            }
            Operand::Constant(ty, bits) => {
                let concrete = self.resolve(ty)?;
                self.push_constant(concrete, bits as u128)
            }
            Operand::WideConstant(ty, bits) => {
                let concrete = self.resolve(ty)?;
                self.push_constant(concrete, bits)
            }
        }
    }

    pub fn push_constant(&mut self, ty: Concrete, bits: u128) -> Lower<Class> {
        let info = self.info(ty)?;
        match info.class {
            Class::Zero => {}
            Class::I32 => {
                let scalar = self.scalar(ty)?;
                self.f.code.i32_const(canonical_constant(scalar, bits));
            }
            Class::I64 => self.f.code.i64_const(bits as u64 as i64),
            Class::F32 => self.f.code.f32_const_bits(bits as u32),
            Class::F64 => self.f.code.f64_const_bits(bits as u64),
            Class::Memory => return no("a constant in memory is read as a scalar"),
        }
        Ok(info.class)
    }

    pub fn push_class(&mut self, operand: Operand, expected: Class) -> Lower<()> {
        let found = self.push(operand)?;
        if found != expected {
            return no("an operand has another class than its operator");
        }
        Ok(())
    }

    pub fn push_wide(&mut self, operand: Operand) -> Lower<()> {
        let class = self.push(operand)?;
        match class {
            Class::I64 => Ok(()),
            Class::I32 => {
                self.f.code.op(op::I64_EXTEND_I32_U);
                Ok(())
            }
            _ => no("an operand is not an integer or a pointer"),
        }
    }

    pub fn push_pointer(&mut self, operand: Operand) -> Lower<()> {
        self.push_class(operand, Class::I64)?;
        self.f.code.op(op::I32_WRAP_I64);
        Ok(())
    }

    pub fn pointer_addr(&mut self, operand: Operand) -> Lower<Addr> {
        self.push_pointer(operand)?;
        let local = self.temp(ValType::I32);
        self.f.code.local_set(local);
        Ok(Addr::Local(local, 0))
    }

    pub fn address(&mut self, operand: Operand) -> Lower<Addr> {
        match operand {
            Operand::Copy(local) => {
                let slot = self.slot(local)?;
                match slot.class {
                    Class::Memory => {
                        let fixed = self.fixed(local);
                        if fixed != 0 {
                            return Ok(Addr::Fixed(fixed));
                        }
                        if slot.borrowed {
                            return Ok(Addr::Local(slot.index, 0));
                        }
                        self.spill(slot)?;
                        Ok(Addr::Frame(slot.index))
                    }
                    Class::Zero => Ok(Addr::Frame(0)),
                    _ => no("a scalar is read as a value in memory"),
                }
            }
            Operand::Constant(ty, bits) => {
                let concrete = self.resolve(ty)?;
                self.constant_address(concrete, bits as u128)
            }
            Operand::WideConstant(ty, bits) => {
                let concrete = self.resolve(ty)?;
                self.constant_address(concrete, bits)
            }
        }
    }

    fn constant_address(&mut self, ty: Concrete, bits: u128) -> Lower<Addr> {
        let info = self.info(ty)?;
        if info.class == Class::Zero {
            return Ok(Addr::Frame(0));
        }
        if info.class != Class::Memory {
            return no("a scalar constant is read as a value in memory");
        }
        let offset = self.frame_alloc(info.size, info.align)?;
        let is_integer = match self.scalar(ty) {
            Ok(scalar) => is_wide(scalar),
            Err(_) => false,
        };
        if is_integer {
            let low = self.push_base(Addr::Frame(offset));
            self.f.code.i64_const(bits as u64 as i64);
            self.f.code.memory(op::I64_STORE, low);
            let high = self.push_base(Addr::Frame(offset + 8));
            self.f.code.i64_const((bits >> 64) as u64 as i64);
            self.f.code.memory(op::I64_STORE, high);
        } else if bits != 0 {
            return no("an aggregate constant has bits");
        }
        Ok(Addr::Frame(offset))
    }

    pub fn canonical(&mut self, scalar: Scalar) {
        match scalar {
            Scalar::Int(int) => {
                let width = int.width();
                if width == 8 {
                    if int.is_signed() {
                        self.f.code.op(op::I32_EXTEND8_S);
                    } else {
                        self.f.code.i32_const(0xff);
                        self.f.code.op(op::I32_AND);
                    }
                } else if width == 16 {
                    if int.is_signed() {
                        self.f.code.op(op::I32_EXTEND16_S);
                    } else {
                        self.f.code.i32_const(0xffff);
                        self.f.code.op(op::I32_AND);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn unsigned_bits(&mut self, scalar: Scalar) {
        let width = int_width(scalar);
        if is_signed(scalar) && width < 32 {
            self.f.code.i32_const(((1u32 << width) - 1) as i32);
            self.f.code.op(op::I32_AND);
        }
    }

    pub fn store_local(&mut self, target: u32) -> Lower<()> {
        let slot = self.slot(target)?;
        match slot.class {
            Class::Zero => Ok(()),
            Class::Memory => no("a scalar is assigned to a value in memory"),
            _ => {
                self.f.code.local_set(slot.index);
                Ok(())
            }
        }
    }

    pub fn move_operand(&mut self, to: Addr, operand: Operand) -> Lower<()> {
        let ty = self.operand_type(operand)?;
        let info = self.info(ty)?;
        match info.class {
            Class::Zero => Ok(()),
            Class::Memory => {
                let is_uninit = match operand {
                    Operand::Constant(_, 0) => !self.is_wide_type(ty),
                    _ => false,
                };
                if is_uninit {
                    return Ok(());
                }
                match self.operand_parts(operand) {
                    Some(parts) => return self.store_parts(to, &parts),
                    None => {}
                }
                let from = self.address(operand)?;
                self.copy(to, from, info.size);
                Ok(())
            }
            _ => {
                let scalar = self.scalar(ty)?;
                let store = self.store_op(scalar)?;
                let offset = self.push_base(to);
                self.push(operand)?;
                self.f.code.memory(store, offset);
                Ok(())
            }
        }
    }

    pub fn is_wide_type(&self, ty: Concrete) -> bool {
        match self.scalar(ty) {
            Ok(scalar) => is_wide(scalar),
            Err(_) => false,
        }
    }
}

pub fn canonical_constant(scalar: Scalar, bits: u128) -> i32 {
    match scalar {
        Scalar::Int(int) => {
            let width = int.width();
            if width >= 32 {
                return bits as u32 as i32;
            }
            let mask = (1u32 << width) - 1;
            let low = (bits as u32) & mask;
            if int.is_signed() && low >> (width - 1) == 1 {
                (low | !mask) as i32
            } else {
                low as i32
            }
        }
        _ => bits as u32 as i32,
    }
}
