//! DEX String literals use the file-local string table and the VM UTF-16 intern pool.
use super::{Frame, Register};
use crate::{Engine, Error};
impl Frame<'_> {
    pub(super) fn string_literal(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<usize, Error> {
        let destination = usize::from(instruction >> 8);
        if destination >= self.registers.len() {
            return Err(self.invalid("const-string destination out of bounds"));
        }
        let jumbo = instruction as u8 == 0x1b;
        let mut index = u32::from(self.unit(1)?);
        if jumbo {
            index |= u32::from(self.unit(2)?) << 16;
        }
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("const-string caller DEX source unavailable"))?;
        let units = source
            .dex()?
            .string_units(index as usize)
            .map_err(|_| self.invalid("invalid const-string index or MUTF-8 data"))?;
        let object = engine.intern_utf16_string(&units)?;
        self.set(destination, Register::Reference(object))?;
        Ok(if jumbo { 3 } else { 2 })
    }
}
