//! DEX word/reference/wide results and immediate move-result pairing.
use super::{Frame, Register};
use crate::{java::Type, Engine, Error};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::java) enum Returned {
    Void,
    Word(u32),
    Wide(u64),
    Reference(u64),
}
impl Frame<'_> {
    pub(super) fn returned(
        &self,
        opcode: u8,
        a: usize,
        engine: Option<&mut Engine>,
    ) -> Result<Returned, Error> {
        let result = super::super::Descriptor::parse(&self.method.descriptor)?.result;
        match (opcode, result) {
            (0x0e, None) if a == 0 => Ok(Returned::Void),
            (0x10, Some(Type::Primitive(b'J' | b'D'))) => Ok(Returned::Wide(self.wide(a)?)),
            (0x0f, Some(Type::Primitive(kind))) if !matches!(kind, b'J' | b'D') => {
                let Register::Word(value) = self.get(a)? else {
                    return Err(self.invalid("return requires word"));
                };
                Ok(Returned::Word(value))
            }
            (0x11, Some(Type::Object(_) | Type::Array(_, _))) => {
                let reference = match self.get(a)? {
                    Register::Reference(value) => value,
                    Register::Word(0) => 0,
                    _ => return Err(self.invalid("return-object requires reference")),
                };
                let target = self.method.descriptor.split_once(')').unwrap().1;
                check_reference(engine, reference, target)?;
                Ok(Returned::Reference(reference))
            }
            _ => Err(self.invalid("return opcode differs from method result type")),
        }
    }
    pub(super) fn move_result(&mut self, opcode: u8, a: usize) -> Result<(), Error> {
        let result = self
            .pending_result
            .take()
            .ok_or_else(|| self.invalid("move-result must immediately follow invocation"))?;
        match (opcode, result) {
            (0x0a, Returned::Word(value)) => self.set(a, Register::Word(value)),
            (0x0b, Returned::Wide(value)) => self.set_wide(a, value),
            (0x0c, Returned::Reference(value)) => self.set(a, Register::Reference(value)),
            _ => Err(self.invalid("move-result kind differs from invocation result")),
        }
    }
}
pub(super) fn check_reference(
    engine: Option<&mut Engine>,
    reference: u64,
    target: &str,
) -> Result<(), Error> {
    if reference == 0 {
        return Ok(());
    }
    let engine = engine.ok_or_else(|| {
        Error::InvalidJavaMethod("reference validation requires VM identity".into())
    })?;
    if !super::super::assignability::reference(engine, reference, target)? {
        return Err(Error::InvalidJavaMethod(
            "method reference type mismatch".into(),
        ));
    }
    Ok(())
}
