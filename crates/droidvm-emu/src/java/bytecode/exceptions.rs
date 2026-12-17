//! Dispatch explicit DEX throws on the current interpreter stack. Only an
//! actual VM Throwable can reach a catch block. Host failures remain errors.
use super::{Frame, Register};
use crate::{
    java::{archive, assignability, classes, instances::Construction},
    Engine, Error,
};

impl Frame<'_> {
    pub(super) fn exception_operand(
        &self,
        engine: &mut Engine,
        register: usize,
    ) -> Result<u64, Error> {
        let object = match self.get(register)? {
            Register::Reference(id) if id != 0 => id,
            Register::Reference(0) | Register::Word(0) => {
                return crate::java::constructors::throwable::throw_null(engine)
            }
            _ => return Err(self.invalid("throw requires a reference")),
        };
        let Some(instance) = engine.java_instances.values.get(&object) else {
            return Err(self.invalid("throw requires a typed Throwable instance"));
        };
        if instance.construction != Construction::Complete
            || !assignability::reference(engine, object, "Ljava/lang/Throwable;")?
        {
            return Err(self.invalid("throw requires a constructed Throwable"));
        }
        Ok(object)
    }

    fn handler_for(&self, engine: &mut Engine, object: u64) -> Result<Option<usize>, Error> {
        let Some(table) = self.code().exceptions.as_ref() else {
            return Ok(None);
        };
        let i = table
            .ranges
            .partition_point(|range| (range.end as usize) <= self.pc);
        let Some(range) = table.ranges.get(i).filter(|r| r.start as usize <= self.pc) else {
            return Ok(None);
        };
        let handler = &table.handlers[range.handler];
        for (descriptor, target) in &handler.typed {
            let class = classes::name(descriptor)?;
            match archive::ensure_loaded(engine, &class) {
                Ok(()) => {}
                // ART skips unresolvable catch types. Never swallow a failure
                // in DEX parsing, resource accounting or the host backend.
                Err(Error::JavaClassInitializationUnavailable(missing)) if missing == class => {
                    continue
                }
                Err(error) => return Err(error),
            }
            if assignability::reference(engine, object, descriptor)? {
                return Ok(Some(*target as usize));
            }
        }
        Ok(handler.catch_all.map(|pc| pc as usize))
    }

    pub(super) fn catch(&mut self, engine: &mut Engine, object: u64) -> Result<bool, Error> {
        let Some(target) = self.handler_for(engine, object)? else {
            return Ok(false);
        };
        self.pc = target;
        self.pending_result = None;
        let first = self.unit(0)?;
        // A handler can discard the exception by omitting move-exception.
        // Consume it only on this exceptional edge, never on fallthrough.
        if first as u8 == 0x0d {
            self.charge_step(Some(engine), &mut 0)?;
            self.set(usize::from(first >> 8), Register::Reference(object))?;
            self.pc += 1;
        }
        Ok(true)
    }
}
