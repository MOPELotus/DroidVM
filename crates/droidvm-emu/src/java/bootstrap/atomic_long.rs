// Android 16 AtomicLong.java:55–100. ART runtime/native/
// java_util_concurrent_atomic_AtomicLong.cc:29–31 asks QuasiAtomic;
// runtime/base/quasi_atomic.h:49–52,151–153 uses no swap mutex on ARM64.
use super::{class_value::store, invoke};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
const OWNER: &str = "java/util/concurrent/atomic/AtomicLong";
const NUMBER: &str = "java/lang/Number";
const HANDLE: &str = "Ljava/lang/invoke/VarHandle;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    store(e, OWNER, "VM_SUPPORTS_LONG_CAS", "Z", Operand::Word(1))?;
    let lookup = invoke::caller_lookup(e, OWNER)?;
    let handle = invoke::find_field_handle(e, lookup, OWNER, "value", "J")?;
    store(e, OWNER, "VALUE", HANDLE, Operand::Reference(handle))
}

fn invalid() -> Error {
    Error::InvalidJavaObject("unverified AtomicLong receiver or binding".into())
}
fn slot(e: &mut Engine, id: u64) -> Result<&mut i64, Error> {
    let Some(Value::Reference(handle)) = e.java_methods.classes[OWNER]
        .fields
        .get(&("VALUE".into(), HANDLE.into()))
    else {
        return Err(invalid());
    };
    let field = e
        .java_methods
        .field_handles
        .get(handle)
        .filter(|f| {
            f.owner == OWNER && f.name == "value" && f.descriptor == "J" && f.access_flags == 0x42
        })
        .ok_or_else(invalid)?;
    let Some(Value::Long(value)) = e
        .java_instances
        .values
        .get_mut(&id)
        .filter(|o| o.class == OWNER && o.construction == Construction::Complete)
        .and_then(|o| {
            o.fields.get_mut(&(
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ))
        })
    else {
        return Err(invalid());
    };
    Ok(value)
}

impl Engine {
    /// Construct an independent managed `AtomicLong` with its full-width value.
    pub fn new_atomic_long(&mut self, initial: i64) -> Result<u64, Error> {
        construct(self, &[NUMBER, OWNER], |e, id, owner| {
            if owner == OWNER {
                assign(e, id, owner, "value", "J", Value::Long(initial))?;
            }
            Ok(())
        })
    }
    pub fn atomic_long_value(&mut self, id: u64) -> Result<i64, Error> {
        Ok(*slot(self, id)?)
    }
    /// Exclusive VM access excludes guest scheduling between compare and store.
    pub fn atomic_long_compare_and_set(
        &mut self,
        id: u64,
        expected: i64,
        update: i64,
    ) -> Result<bool, Error> {
        let value = slot(self, id)?;
        if *value != expected {
            return Ok(false);
        }
        *value = update;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_cas_checks_high_bits_and_uses_the_real_long_binding() {
        let mut e = Engine::new().unwrap();
        assert!(e.atomic_long_value(0).is_err());
        let id = e.new_atomic_long(i64::MIN).unwrap();
        let other = e.new_atomic_long(0).unwrap();
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("VM_SUPPORTS_LONG_CAS".into(), "Z".into())],
            Value::Boolean(true)
        );
        assert!(!e.atomic_long_compare_and_set(id, 0, 1).unwrap());
        assert_eq!(e.atomic_long_value(id).unwrap(), i64::MIN);
        assert!(e
            .atomic_long_compare_and_set(id, i64::MIN, i64::MAX)
            .unwrap());
        assert_eq!(e.atomic_long_value(id).unwrap(), i64::MAX);
        assert_eq!(e.atomic_long_value(other).unwrap(), 0);
        e.java_methods.field_handles.clear();
        assert!(e.atomic_long_compare_and_set(id, i64::MAX, 42).is_err());
    }
}
