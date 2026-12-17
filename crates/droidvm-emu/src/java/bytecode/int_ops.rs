// DEX integer operations. See ART android-16.0.0_r1 interpreter_switch_impl-inl.h
// and interpreter_common.h (DoIntDivide, DoIntRemainder).
use super::{Arithmetic, Frame, Register};
use crate::Error;

impl Frame<'_> {
    pub(super) fn int_op(&mut self, instruction: u16) -> Result<Arithmetic, Error> {
        let opcode = instruction as u8;
        let aa = usize::from(instruction >> 8);
        let (a, b) = (aa & 15, aa >> 4);
        // The binary forms use the same operation order. Normalize to 23x
        // opcodes before evaluation and read both operands before any write.
        let (op, dest, lhs, rhs, width) = match opcode {
            0x7b | 0x7c | 0x8d..=0x8f => {
                let v = self.word(b)?;
                let bits = match opcode {
                    0x7b => v.wrapping_neg(),
                    0x7c => !v,
                    0x8d => v as i8 as u32,
                    0x8e => u32::from(v as u16),
                    _ => v as i16 as u32,
                };
                self.set(a, Register::Word(bits))?;
                return Ok(Arithmetic::Advance(1));
            }
            0x90..=0x9a => {
                let input = usize::from(self.unit(1)?);
                (
                    opcode,
                    aa,
                    self.word(input & 255)? as i32,
                    self.word(input >> 8)? as i32,
                    2,
                )
            }
            0xb0..=0xba => (
                opcode - 0x20,
                a,
                self.word(a)? as i32,
                self.word(b)? as i32,
                1,
            ),
            0xd0..=0xd7 => (
                opcode - 0x40,
                a,
                self.word(b)? as i32,
                i32::from(self.unit(1)? as i16),
                2,
            ),
            0xd8..=0xe2 => {
                let input = self.unit(1)?;
                (
                    opcode - 0x48,
                    aa,
                    self.word(usize::from(input & 255))? as i32,
                    i32::from((input >> 8) as i8),
                    2,
                )
            }
            _ => return Err(self.unsupported(opcode)),
        };
        if dest >= self.registers.len() {
            return Err(self.invalid("integer destination out of bounds"));
        }
        let value = match op {
            0x90 => lhs.wrapping_add(rhs),
            0x91 if matches!(opcode, 0xd1 | 0xd9) => rhs.wrapping_sub(lhs),
            0x91 => lhs.wrapping_sub(rhs),
            0x92 => lhs.wrapping_mul(rhs),
            0x93 | 0x94 if rhs == 0 => {
                return Ok(Arithmetic::DivideByZero);
            }
            0x93 => lhs.wrapping_div(rhs),
            0x94 => lhs.wrapping_rem(rhs),
            0x95 => lhs & rhs,
            0x96 => lhs | rhs,
            0x97 => lhs ^ rhs,
            0x98 => lhs << (rhs & 31),
            0x99 => lhs >> (rhs & 31),
            0x9a => ((lhs as u32) >> (rhs & 31)) as i32,
            _ => return Err(self.unsupported(opcode)),
        };
        self.set(dest, Register::Word(value as u32))?;
        Ok(Arithmetic::Advance(width))
    }
}
