use super::*;
use crate::java::{classes::State, instances::Construction};

const MANAGER: &str = "android/app/ActivityManager";
const CREATOR: &str = "Landroid/os/Parcelable$Creator;";

fn create(e: &mut Engine, owner: &str) -> (u64, u64) {
    let descriptor = format!("L{owner};");
    let id = new_default(e, MANAGER, &descriptor).unwrap();
    let object = &e.java_instances.values[&id];
    assert_eq!(object.class, owner);
    assert_eq!(object.construction, Construction::Complete);
    assert!(object.constructed_owners.contains("java/lang/Object"));
    assert!(object.constructed_owners.contains(owner));
    let class = &e.java_methods.classes[owner];
    assert_eq!(class.state, State::Initialized);
    let Value::Reference(creator) = class.fields[&("CREATOR".into(), CREATOR.into())] else {
        panic!()
    };
    let v = &e.java_instances.values[&creator];
    assert_eq!(v.class, format!("{owner}$1"));
    assert_eq!(v.construction, Construction::Complete);
    assert!(assignability::reference(e, creator, CREATOR).unwrap());
    assert!(assignability::reference(e, id, "Landroid/os/Parcelable;").unwrap());
    (id, creator)
}

#[test]
fn default_information_objects_are_independent_and_creators_are_per_class() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let (memory, first) = create(&mut e, MEMORY);
    assert_eq!(e.java_methods.classes[PROCESS].state, State::Uninitialized);
    let fields = e.java_instances.values[&memory]
        .fields
        .iter()
        .filter(|((owner, _, _), _)| owner == MEMORY);
    assert_eq!(fields.clone().count(), 9);
    for ((_, name, _), value) in fields {
        if name == "lowMemory" {
            assert_eq!(*value, Value::Boolean(false));
        } else {
            assert_eq!(*value, Value::Long(0));
        }
    }
    assign(&mut e, memory, MEMORY, "availMem", "J", Value::Long(42)).unwrap();
    let (other, shared) = create(&mut e, MEMORY);
    assert_eq!(first, shared);
    assert_ne!(memory, other);
    assert_eq!(
        e.java_instances.values[&other].fields[&(MEMORY.into(), "availMem".into(), "J".into())],
        Value::Long(0)
    );
    let (process, second) = create(&mut e, PROCESS);
    assert_ne!(first, second);
    let fields = e.java_instances.values[&process]
        .fields
        .iter()
        .filter(|((owner, _, _), _)| owner == PROCESS);
    assert_eq!(fields.clone().count(), 16);
    for ((_, name, _), value) in fields {
        let expected = match name.as_str() {
            "processName" | "pkgList" | "pkgDeps" | "importanceReasonComponent" => {
                Value::Reference(0)
            }
            "importance" => Value::Int(100),
            "processState" => Value::Int(6),
            "isFocused" => Value::Boolean(false),
            "lastActivityTime" => Value::Long(0),
            _ => Value::Int(0),
        };
        assert_eq!(*value, expected, "{name}");
    }
    if let Some(manager) = e.java_methods.classes.get(MANAGER) {
        assert_eq!(manager.state, State::Uninitialized);
    }
}

#[test]
fn process_constants_and_default_constructor_are_distinct_from_the_named_overload() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let (process, _) = create(&mut e, PROCESS);
    let fields = &e.java_methods.classes[PROCESS].fields;
    assert_eq!(fields.len(), 21);
    for (name, value) in [
        ("IMPORTANCE_FOREGROUND", 100),
        ("IMPORTANCE_BACKGROUND", 400),
        ("IMPORTANCE_CACHED", 400),
        ("REASON_UNKNOWN", 0),
        ("FLAG_HAS_ACTIVITIES", 4),
    ] {
        assert_eq!(fields[&(name.into(), "I".into())], Value::Int(value));
    }
    let mut target = droidvm_apk::dex::MemberReference {
        owner: format!("L{PROCESS};"),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    assert!(crate::java::constructors::invoke(&mut e, &target, process).is_err());
    target.descriptor = "(Ljava/lang/String;I[Ljava/lang/String;)V".into();
    assert!(!crate::java::constructors::invoke(&mut e, &target, process).unwrap());
}
