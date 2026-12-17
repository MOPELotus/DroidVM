//! DEX const-class uses the caller's type table and canonical, resolved class identity.
use super::{Frame, Register};
use crate::{Engine, Error};
impl Frame<'_> {
    pub(super) fn class_constant(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let destination = usize::from(instruction >> 8);
        if destination >= self.registers.len() {
            return Err(self.invalid("const-class destination out of bounds"));
        }
        let index = self.unit(1)?;
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("const-class caller DEX source unavailable"))?;
        let descriptor = source
            .dex()?
            .type_descriptor(usize::from(index))
            .map_err(|_| self.invalid("invalid const-class type reference"))?;
        if descriptor == "V" {
            return Err(self.invalid("void const-class is rejected by the DEX verifier"));
        }
        let mirror = super::super::types::resolve(engine, &self.class, &descriptor)?;
        self.set(destination, Register::Reference(mirror))
    }
}
