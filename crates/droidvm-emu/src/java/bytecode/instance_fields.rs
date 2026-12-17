//! DEX 22c instance fields use typed VM storage and the caller's field table.
use super::{Frame, Register};
use crate::java::fields::{self, Operand};
use crate::{Engine, Error};
impl Frame<'_> {
    pub(super) fn instance_field(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let opcode = instruction as u8;
        let register = usize::from((instruction >> 8) & 15);
        let receiver_register = usize::from(instruction >> 12);
        let kind = (opcode - 0x52) % 7;
        if register >= self.registers.len()
            || receiver_register >= self.registers.len()
            || (kind == 1 && register + 1 >= self.registers.len())
        {
            return Err(self.invalid("instance field register out of bounds"));
        }
        let index = self.unit(1)?;
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("field caller DEX source unavailable"))?;
        let target = source
            .dex()?
            .field_reference(usize::from(index))
            .map_err(|_| self.invalid("invalid instance field reference"))?;
        let receiver = match self.get(receiver_register)? {
            Register::Reference(value) => value,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("instance field receiver requires reference")),
        };
        if opcode >= 0x59 {
            let value = match kind {
                1 => Operand::Wide(self.wide(register)?),
                2 => match self.get(register)? {
                    Register::Reference(value) => Operand::Reference(value),
                    Register::Word(0) => Operand::Reference(0),
                    _ => return Err(self.invalid("instance object field requires reference")),
                },
                _ => match self.get(register)? {
                    Register::Word(value) => Operand::Word(value),
                    _ => return Err(self.invalid("instance scalar field requires word")),
                },
            };
            fields::write_instance(
                engine,
                &self.class,
                &self.method.name,
                &target,
                kind,
                receiver,
                value,
            )
        } else {
            match fields::read_instance(engine, &self.class, &target, kind, receiver)? {
                Operand::Word(value) => self.set(register, Register::Word(value)),
                Operand::Wide(value) => self.set_wide(register, value),
                Operand::Reference(value) => self.set(register, Register::Reference(value)),
            }
        }
    }
}
