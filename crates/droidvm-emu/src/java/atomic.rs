//! Android 16 volatile access and bound atomic updates.
mod reference;
use super::{
    fields::{self, Operand},
    instances::Construction,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
pub(super) use reference::{reference_compare_and_set, reference_get, REFERENCE};

pub(super) const BOOLEAN: &str = "java/util/concurrent/atomic/AtomicBoolean";
pub(super) const INTEGER: &str = "java/util/concurrent/atomic/AtomicInteger";

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[(&str, &str)] = match owner {
        REFERENCE => reference::METHODS,
        BOOLEAN => &[("get", "()Z"), ("set", "(Z)V"), ("getAndSet", "(Z)Z")],
        INTEGER => &[("get", "()I"), ("set", "(I)V")],
        _ => &[],
    };
    methods.iter().map(|&(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 0x11,
        code: None,
    })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("unverified atomic value access".into())
}

pub(super) fn declared(e: &Engine, owner: &str, name: &str, desc: &str) -> Result<bool, Error> {
    if !definitions(owner).any(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    let field_type = if owner == REFERENCE {
        reference::OBJECT
    } else {
        "I"
    };
    if !e.java_methods.classes.get(owner).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 0x11 && m.code.is_none()
            })
            && class.definition.fields.iter().any(|f| {
                f.name == "value"
                    && f.descriptor == field_type
                    && f.access_flags == 0x42
                    && !f.is_static
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

pub(super) fn access(
    e: &mut Engine,
    owner: &str,
    id: u64,
    write: Option<u32>,
) -> Result<Option<u32>, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: "value".into(),
        descriptor: "I".into(),
    };
    if let Some(word) = write {
        if owner == BOOLEAN && word > 1 {
            return Err(invalid());
        }
        fields::write_instance(e, owner, "set", &target, 0, id, Operand::Word(word))?;
        Ok(None)
    } else {
        let Operand::Word(value) = fields::read_instance(e, owner, &target, 0, id)? else {
            return Err(invalid());
        };
        Ok(Some(if owner == BOOLEAN {
            u32::from(value != 0)
        } else {
            value
        }))
    }
}

// Bootstrap getAndAdd has no scheduling point between read and wrapping
// update. Require the real AtomicInteger VarHandle and completed receiver.
pub(super) fn get_and_add(e: &mut Engine, counter: u64, increment: i32) -> Result<i32, Error> {
    add_bound_int(e, INTEGER, "VALUE", "value", counter, increment)
}

pub(super) fn add_bound_int(
    e: &mut Engine,
    owner: &str,
    handle_name: &str,
    field: &str,
    counter: u64,
    increment: i32,
) -> Result<i32, Error> {
    update_bound_int(e, owner, handle_name, field, counter, |old| {
        old.wrapping_add(increment)
    })
}

// AtomicBoolean.java:174–175. The VarHandle targets an int, even though
// callers supply a boolean. Any nonzero previous int represents true.
pub(super) fn get_and_set_boolean(e: &mut Engine, id: u64, input: u32) -> Result<u32, Error> {
    if input > 1 {
        return Err(invalid());
    }
    let old = update_bound_int(e, BOOLEAN, "VALUE", "value", id, |_| input as i32)?;
    Ok(u32::from(old != 0))
}

// No guest callback or scheduler yield occurs between the volatile load
// and store. Both use the same backing slot as DEX and JNI field access.
fn update_bound_int(
    e: &mut Engine,
    owner: &str,
    handle_name: &str,
    field: &str,
    counter: u64,
    update: impl FnOnce(i32) -> i32,
) -> Result<i32, Error> {
    use super::values::Value;
    let Some(Value::Reference(handle)) = e.java_methods.classes.get(owner).and_then(|class| {
        class
            .fields
            .get(&(handle_name.into(), "Ljava/lang/invoke/VarHandle;".into()))
    }) else {
        return Err(invalid());
    };
    let binding = e
        .java_methods
        .field_handles
        .get(handle)
        .filter(|f| {
            f.owner == owner
                && f.name == field
                && f.descriptor == "I"
                && f.access_flags == 0x42
                && f.access_modes == 0x7fff_ffff
        })
        .ok_or_else(invalid)?;
    let slot = e
        .java_instances
        .values
        .get_mut(&counter)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| {
            v.fields.get_mut(&(
                binding.owner.clone(),
                binding.name.clone(),
                binding.descriptor.clone(),
            ))
        });
    let slot = slot.ok_or_else(invalid)?;
    let Value::Int(old) = fields::load_slot(slot, binding.access_flags) else {
        return Err(invalid());
    };
    fields::store_slot(slot, binding.access_flags, Value::Int(update(old)));
    Ok(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors, instances};
    #[test]
    fn boolean_exchange_requires_a_valid_receiver_input_and_handle() {
        let mut e = Engine::new().unwrap();
        let target = MemberReference {
            owner: format!("L{BOOLEAN};"),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        let id = instances::allocate(&mut e, BOOLEAN, &target.owner).unwrap();
        assert!(get_and_set_boolean(&mut e, id, 1).is_err());
        assert!(constructors::invoke(&mut e, &target, id).unwrap());
        assert!(get_and_set_boolean(&mut e, id, 2).is_err());
        assert_eq!(get_and_set_boolean(&mut e, id, 1).unwrap(), 0);
        e.java_methods.field_handles.clear();
        assert!(get_and_set_boolean(&mut e, id, 0).is_err());
        assert_eq!(access(&mut e, BOOLEAN, id, None).unwrap(), Some(1));
    }
    #[test]
    fn counter_wraps_and_requires_a_live_field_binding() {
        let mut e = Engine::new().unwrap();
        let target = MemberReference {
            owner: format!("L{INTEGER};"),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        let id = instances::allocate(&mut e, INTEGER, &target.owner).unwrap();
        assert!(get_and_add(&mut e, id, 1).is_err());
        assert!(constructors::invoke(&mut e, &target, id).unwrap());
        assert_eq!(get_and_add(&mut e, id, i32::MAX).unwrap(), 0);
        assert_eq!(get_and_add(&mut e, id, 1).unwrap(), i32::MAX);
        assert_eq!(get_and_add(&mut e, id, -1).unwrap(), i32::MIN);
        e.java_methods.field_handles.clear();
        assert!(get_and_add(&mut e, id, 1).is_err());
        assert_eq!(
            access(&mut e, INTEGER, id, None).unwrap(),
            Some(i32::MAX as u32)
        );
    }
}
