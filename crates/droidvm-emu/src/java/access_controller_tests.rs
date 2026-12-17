//! Android 16 libcore `AccessController.getContext()` and its empty context constructor.
use super::{classes::State, instances::Construction};
use crate::{jni, Engine, Error, RegisterARM64};
use std::collections::HashSet;

const OWNER: &str = "java/security/AccessController";
const CONTEXT: &str = "java/security/AccessControlContext";
const SIGNATURE: &str = "()Ljava/security/AccessControlContext;";

fn dispatch(e: &mut Engine, slot: u32, class: u64, method: u64, arg: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, method)?;
    e.uc.reg_write(RegisterARM64::X3, arg)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn lookup(e: &mut Engine, slot: u32, class: u64, signature: &str) -> Result<u64, Error> {
    let name = b"getContext\0";
    let text = e.alloc_data((name.len() + signature.len() + 1) as u64, 8)?;
    e.write(text, name)?;
    let descriptor = text + name.len() as u64;
    e.write(descriptor, format!("{signature}\0").as_bytes())?;
    dispatch(e, slot, class, text, descriptor)
}

#[test]
fn all_static_object_calls_create_fresh_fully_constructed_empty_contexts() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let method = lookup(&mut e, 113, class, SIGNATURE).unwrap();
    assert_ne!(method, 0);
    assert_eq!(lookup(&mut e, 113, class, SIGNATURE).unwrap(), method);
    assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
    let mut objects = HashSet::new();
    for slot in 114..=116 {
        for _ in 0..2 {
            let handle = dispatch(&mut e, slot, class, method, 0).unwrap();
            let object = jni::resolve_reference(&e, handle).unwrap();
            assert_ne!(object, 0);
            assert!(objects.insert(object), "reused context in slot {slot}");
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, CONTEXT);
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.constructed_owners.len(), 2);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(instance.constructed_owners.contains(CONTEXT));
            // No context-specific fields. Retain both inherited ART Object fields.
            assert_eq!(instance.fields.len(), 2);
            for (name, ty, value) in [
                (
                    "shadow$_klass_",
                    "Ljava/lang/Class;",
                    super::values::Value::Reference(e.classes[CONTEXT]),
                ),
                ("shadow$_monitor_", "I", super::values::Value::Int(0)),
            ] {
                assert_eq!(
                    instance.fields[&("java/lang/Object".into(), name.into(), ty.into())],
                    value
                );
            }
        }
    }
    assert_eq!(e.java_methods.classes[CONTEXT].state, State::Initialized);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn invalid_context_lookups_and_calls_publish_no_ids_or_instances() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let other = e.intern_class(CONTEXT).unwrap();
    let method = lookup(&mut e, 113, class, SIGNATURE).unwrap();
    let methods = e.java_methods.ids.len();
    assert!(lookup(&mut e, 33, class, SIGNATURE).is_err());
    assert!(lookup(&mut e, 113, class, "()Ljava/lang/Object;").is_err());
    assert!(lookup(
        &mut e,
        113,
        class,
        "(I)Ljava/security/AccessControlContext;"
    )
    .is_err());
    assert_eq!(e.java_methods.ids.len(), methods);
    assert_eq!(jni::pending(&e), None);
    let before = e.objects.next;
    for (slot, receiver, id) in [
        (114, class, 0),
        (114, other, method),
        (129, class, method),
        (133, class, method),
        (143, class, method),
    ] {
        assert!(dispatch(&mut e, slot, receiver, id, 0).is_err());
        assert_eq!(e.objects.next, before);
        assert_eq!(jni::pending(&e), None);
    }
}
