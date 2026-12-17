//! Android 16 ART `interpreter_common.cc`:1392–1468. Both 35c and 3rc
//! produce a result reference without touching the source registers.
use super::{Frame, Register, Returned};
use crate::{
    java::{arrays, assignability},
    Engine, Error,
};

impl Frame<'_> {
    pub(super) fn filled_new_array(
        &mut self,
        e: &mut Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let index = usize::from(self.unit(1)?);
        let packed = self.unit(2)?;
        let mut inputs = Vec::new();
        match instruction as u8 {
            0x24 => {
                let count = usize::from(instruction >> 12);
                if count > 5 {
                    return Err(self.invalid("filled-new-array exceeds five registers"));
                }
                for i in 0..count {
                    let n = if i == 4 {
                        instruction >> 8
                    } else {
                        packed >> (4 * i)
                    };
                    inputs.push(self.get(usize::from(n & 15))?);
                }
            }
            0x25 => {
                let start = usize::from(packed);
                let end = start + usize::from(instruction >> 8);
                if end > self.registers.len() {
                    return Err(self.invalid("filled-new-array/range outside register file"));
                }
                for n in start..end {
                    inputs.push(self.get(n)?);
                }
            }
            _ => return Err(self.invalid("expected filled-new-array")),
        }
        let source = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("filled-new-array needs DEX source"))?;
        let ty = source
            .dex()?
            .type_descriptor(index)
            .map_err(|_| self.invalid("invalid filled-new-array type index"))?;
        let count = inputs.len();
        let array = match ty.strip_prefix('[') {
            Some("I") => {
                let mut data = Vec::with_capacity(count * 2);
                for reg in inputs {
                    let Register::Word(word) = reg else {
                        return Err(self.invalid("filled int array requires words"));
                    };
                    data.extend([word as u16, (word >> 16) as u16]);
                }
                let id = arrays::allocate(e, &self.class, &ty, count as i32)?;
                arrays::fill(e, id, 4, count, &data)?;
                id
            }
            Some(component) if component.starts_with(['L', '[']) => {
                let mut ids = Vec::with_capacity(count);
                for reg in inputs {
                    let id = match reg {
                        Register::Reference(id) => id,
                        Register::Word(0) => 0,
                        _ => return Err(self.invalid("filled reference array requires references")),
                    };
                    if !assignability::reference(e, id, component)? {
                        return Err(self.invalid("filled-new-array incompatible element"));
                    }
                    ids.push(id);
                }
                let id = arrays::allocate(e, &self.class, &ty, count as i32)?;
                for (i, value) in (0..).zip(ids) {
                    arrays::put_reference(e, id, i, value)?;
                }
                id
            }
            Some("J" | "D") | None => {
                return Err(self.invalid("invalid filled-new-array descriptor"))
            }
            // ART throws InternalError for other primitive components.
            Some(_) => return Err(self.unsupported(instruction as u8)),
        };
        self.pending_result = Some(Returned::Reference(array));
        Ok(())
    }
}
