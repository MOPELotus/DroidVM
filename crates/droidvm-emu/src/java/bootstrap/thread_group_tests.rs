//! Android 16 libcore `ThreadGroup` static initialization and first child insertion.
use crate::java::{
    arrays,
    classes::{self, State},
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine};

const OWNER: &str = "java/lang/ThreadGroup";
const GROUP: &str = "Ljava/lang/ThreadGroup;";
const GROUPS: &str = "[Ljava/lang/ThreadGroup;";

fn group(e: &Engine, name: &str) -> u64 {
    let Value::Reference(id) = e.java_methods.classes[OWNER].fields[&(name.into(), GROUP.into())]
    else {
        panic!("expected a static ThreadGroup reference");
    };
    assert_ne!(id, 0);
    id
}

fn check_group(e: &Engine, id: u64, name: &str, parent: u64, count: i32) -> u64 {
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.class, OWNER);
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    assert!(instance.constructed_owners.contains(OWNER));
    let field = |key: &str, ty: &str| &instance.fields[&(OWNER.into(), key.into(), ty.into())];
    let Value::Reference(text) = field("name", "Ljava/lang/String;") else {
        panic!("expected a group name");
    };
    assert_eq!(
        String::from_utf16(&strings::contents(e, *text).unwrap()).unwrap(),
        name
    );
    for (key, ty, expected) in [
        ("parent", GROUP, Value::Reference(parent)),
        ("maxPriority", "I", Value::Int(10)),
        ("daemon", "Z", Value::Boolean(false)),
        ("destroyed", "Z", Value::Boolean(false)),
        ("nUnstartedThreads", "I", Value::Int(0)),
        ("nthreads", "I", Value::Int(0)),
        ("threads", "[Ljava/lang/Thread;", Value::Reference(0)),
        ("ngroups", "I", Value::Int(count)),
    ] {
        assert_eq!(field(key, ty), &expected, "{name}.{key}");
    }
    let Value::Reference(groups) = field("groups", GROUPS) else {
        panic!("expected a group array reference");
    };
    *groups
}

#[test]
fn initialization_adds_main_as_the_only_system_child_without_initializing_thread() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
    let system = group(&e, "systemThreadGroup");
    let main = group(&e, "mainThreadGroup");
    assert_ne!(system, main);
    let groups = check_group(&e, system, "system", 0, 1);
    assert_eq!(check_group(&e, main, "main", system, 0), 0);
    assert_eq!(arrays::descriptor(&e, groups), Some(GROUPS));
    assert_eq!(arrays::length(&e, groups).unwrap(), 4);
    for (index, expected) in [main, 0, 0, 0].into_iter().enumerate() {
        assert_eq!(
            arrays::get_reference(&e, groups, index as i32).unwrap(),
            expected
        );
    }
    assert!(e
        .java_methods
        .classes
        .get("java/lang/Thread")
        .is_none_or(|class| class.state == State::Uninitialized));
}

#[test]
fn repeated_initialization_preserves_existing_group_objects_and_mutable_state() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let system = group(&e, "systemThreadGroup");
    let main = group(&e, "mainThreadGroup");
    let groups = check_group(&e, system, "system", 0, 1);
    let priority = (OWNER.into(), "maxPriority".into(), "I".into());
    *e.java_instances
        .values
        .get_mut(&main)
        .unwrap()
        .fields
        .get_mut(&priority)
        .unwrap() = Value::Int(7);
    let next = e.objects.next;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    assert_eq!(e.objects.next, next);
    assert_eq!(group(&e, "systemThreadGroup"), system);
    assert_eq!(group(&e, "mainThreadGroup"), main);
    assert_eq!(check_group(&e, system, "system", 0, 1), groups);
    assert_eq!(arrays::get_reference(&e, groups, 0).unwrap(), main);
    assert_eq!(
        e.java_instances.values[&main].fields[&priority],
        Value::Int(7)
    );
}
