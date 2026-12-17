//! Android 16 AtomicReference.java:51–64,87–89,122–124. The field is
//! volatile even for `get()`, which does not dispatch through the `VarHandle`.
use super::{fields, invalid, Construction, Engine, Error, MemberReference, Operand};
use crate::java::{assignability, values::Value};

pub(in crate::java) const REFERENCE: &str = "java/util/concurrent/atomic/AtomicReference";
pub(super) const OBJECT: &str = "Ljava/lang/Object;";
pub(super) const METHODS: &[(&str, &str)] = &[
    ("get", "()Ljava/lang/Object;"),
    ("compareAndSet", "(Ljava/lang/Object;Ljava/lang/Object;)Z"),
];

fn check_receiver(e: &Engine, id: u64) -> Result<(), Error> {
    if !e.java_instances.values.get(&id).is_some_and(|o| {
        o.construction == Construction::Complete && o.constructed_owners.contains(REFERENCE)
    }) {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::java) fn reference_get(e: &mut Engine, id: u64) -> Result<u64, Error> {
    check_receiver(e, id)?;
    let field = MemberReference {
        owner: format!("L{REFERENCE};"),
        name: "value".into(),
        descriptor: OBJECT.into(),
    };
    let Operand::Reference(value) = fields::read_instance(e, REFERENCE, &field, 2, id)? else {
        return Err(invalid());
    };
    if !assignability::reference(e, value, OBJECT)? {
        return Err(invalid());
    }
    Ok(value)
}

pub(in crate::java) fn reference_compare_and_set(
    e: &mut Engine,
    id: u64,
    expected: u64,
    value: u64,
) -> Result<bool, Error> {
    check_receiver(e, id)?;
    for arg in [expected, value] {
        if !assignability::reference(e, arg, OBJECT)? {
            return Err(invalid());
        }
    }
    let Some(Value::Reference(handle)) = e.java_methods.classes.get(REFERENCE).and_then(|class| {
        class
            .fields
            .get(&("VALUE".into(), "Ljava/lang/invoke/VarHandle;".into()))
    }) else {
        return Err(invalid());
    };
    if !e.java_instances.values.get(handle).is_some_and(|o| {
        o.class == "java/lang/invoke/FieldVarHandle" && o.construction == Construction::Complete
    }) {
        return Err(invalid());
    }
    let binding = e
        .java_methods
        .field_handles
        .get(handle)
        .filter(|f| {
            f.owner == REFERENCE
                && f.name == "value"
                && f.descriptor == OBJECT
                && f.access_flags == 0x42
                && f.access_modes == 0x0007_ffff
                && e.classes.get(REFERENCE) == Some(&f.coordinate)
                && e.classes.get("java/lang/Object") == Some(&f.var_type)
        })
        .ok_or_else(invalid)?;
    let slot = e
        .java_instances
        .values
        .get_mut(&id)
        .and_then(|o| {
            o.fields.get_mut(&(
                binding.owner.clone(),
                binding.name.clone(),
                binding.descriptor.clone(),
            ))
        })
        .ok_or_else(invalid)?;
    // A single guest instruction runs without a yield or callback between
    // the volatile load and conditional store. Compare handles, never equals.
    let Value::Reference(old) = fields::load_slot(slot, binding.access_flags) else {
        return Err(invalid());
    };
    if old != expected {
        return Ok(false);
    }
    fields::store_slot(slot, binding.access_flags, Value::Reference(value));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap, instances};
    #[test]
    fn compare_and_set_requires_the_bound_object_handle_and_valid_references() {
        let mut e = Engine::new().unwrap();
        let descriptor = format!("L{REFERENCE};");
        let raw = instances::allocate(&mut e, REFERENCE, &descriptor).unwrap();
        assert!(reference_get(&mut e, raw).is_err());
        assert!(reference_compare_and_set(&mut e, raw, 0, 0).is_err());
        let id = bootstrap::new_default(&mut e, REFERENCE, &descriptor).unwrap();
        let text = e.new_string("value").unwrap();
        assert!(reference_compare_and_set(&mut e, id, 0, text).unwrap());
        e.current_tid += 1;
        assert_eq!(reference_get(&mut e, id).unwrap(), text);
        for (expected, value) in [(u64::MAX, 0), (text, u64::MAX), (0, u64::MAX)] {
            assert!(reference_compare_and_set(&mut e, id, expected, value).is_err());
        }
        e.java_methods.field_handles.clear();
        assert!(reference_compare_and_set(&mut e, id, text, 0).is_err());
        assert_eq!(reference_get(&mut e, id).unwrap(), text);
    }
}
