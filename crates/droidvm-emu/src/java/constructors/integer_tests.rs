use super::*;
use crate::java::{classes::State, instances};
use droidvm_apk::dex::MemberReference;

const CLASS: &str = "java/lang/Integer";

fn target() -> MemberReference {
    MemberReference {
        owner: format!("L{CLASS};"),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    }
}

#[test]
fn integer_constructor_runs_super_chain_and_writes_the_full_signed_word() {
    let mut e = Engine::new().unwrap();
    let ctor = target();
    let key = (CLASS.into(), "value".into(), "I".into());
    for value in [i32::MIN, -129, -1, 0, 1, 128, i32::MAX] {
        let object = instances::allocate(&mut e, "Caller", &ctor.owner).unwrap();
        assign(&mut e, object, CLASS, "value", "I", Value::Int(!value)).unwrap();
        assert!(invoke_with_int(&mut e, &ctor, object, value).unwrap());
        let instance = &e.java_instances.values[&object];
        assert_eq!(instance.fields[&key], Value::Int(value));
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 3);
        for owner in ["java/lang/Object", "java/lang/Number", CLASS] {
            assert!(instance.constructed_owners.contains(owner));
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        }
        assert!(invoke_with_int(&mut e, &ctor, object, !value).is_err());
        assert_eq!(
            e.java_instances.values[&object].fields[&key],
            Value::Int(value)
        );
    }
}

#[test]
fn integer_constructor_rejects_wrong_arguments_and_receivers_before_assignment() {
    let mut e = Engine::new().unwrap();
    let ctor = target();
    let object = instances::allocate(&mut e, "Caller", &ctor.owner).unwrap();
    let wrong = instances::allocate(&mut e, "Caller", "Ljava/lang/Object;").unwrap();
    assert!(invoke(&mut e, &ctor, object).is_err());
    assert!(invoke_with_boolean(&mut e, &ctor, object, Some(true)).is_err());
    assert!(invoke_with_int(&mut e, &ctor, wrong, 3).is_err());
    assert!(invoke_with_int(&mut e, &ctor, 0, 3).is_err());
    let mut other = target();
    other.descriptor = "(Z)V".into();
    assert!(!invoke_with_int(&mut e, &other, object, 1).unwrap());
    for id in [object, wrong] {
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Allocated);
        assert!(instance.constructed_owners.is_empty());
    }
    assert!(invoke_with_int(&mut e, &ctor, object, 3).unwrap());
}
