//! Android 16 libcore static state of `java.lang.Thread`.
use crate::java::{
    arrays,
    classes::{self, State},
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine};

const OWNER: &str = "java/lang/Thread";
const TRACE: &str = "[Ljava/lang/StackTraceElement;";
const PERMISSION: &str = "Ljava/lang/RuntimePermission;";
const HANDLER: &str = "Ljava/lang/Thread$UncaughtExceptionHandler;";

fn reference(e: &Engine, name: &str, descriptor: &str) -> u64 {
    let Value::Reference(id) =
        e.java_methods.classes[OWNER].fields[&(name.into(), descriptor.into())]
    else {
        panic!("expected reference for Thread.{name}");
    };
    assert_ne!(id, 0, "Thread.{name}");
    id
}

#[test]
fn thread_initializes_constants_and_defaults_without_starting_thread_group() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let class = &e.java_methods.classes[OWNER];
    assert_eq!(class.state, State::Initialized);
    for (name, ty, expected) in [
        ("MIN_PRIORITY", "I", Value::Int(1)),
        ("NORM_PRIORITY", "I", Value::Int(5)),
        ("MAX_PRIORITY", "I", Value::Int(10)),
        ("NO_INHERIT_THREAD_LOCALS", "I", Value::Int(4)),
        ("threadInitNumber", "I", Value::Int(0)),
        ("threadSeqNumber", "J", Value::Long(0)),
        (
            "defaultUncaughtExceptionHandler",
            HANDLER,
            Value::Reference(0),
        ),
        ("uncaughtExceptionPreHandler", HANDLER, Value::Reference(0)),
    ] {
        assert_eq!(
            class.fields[&(name.into(), ty.into())],
            expected,
            "Thread.{name}"
        );
    }
    assert!(e
        .java_methods
        .classes
        .get("java/lang/ThreadGroup")
        .is_none_or(|group| group.state == State::Uninitialized));
}

#[test]
fn thread_creates_empty_trace_and_fully_constructed_android_runtime_permission() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let trace = reference(&e, "EMPTY_STACK_TRACE", TRACE);
    assert_eq!(arrays::descriptor(&e, trace), Some(TRACE));
    assert_eq!(arrays::length(&e, trace).unwrap(), 0);

    let permission = reference(&e, "SUBCLASS_IMPLEMENTATION_PERMISSION", PERMISSION);
    let instance = &e.java_instances.values[&permission];
    assert_eq!(instance.class, "java/lang/RuntimePermission");
    assert_eq!(instance.construction, Construction::Complete);
    let owners = [
        "java/lang/Object",
        "java/security/Permission",
        "java/security/BasicPermission",
        "java/lang/RuntimePermission",
    ];
    assert_eq!(instance.constructed_owners.len(), owners.len());
    for owner in owners {
        assert!(instance.constructed_owners.contains(owner), "{owner}");
    }
    // Android BasicPermission(String) forwards "" to Permission(String).
    let key = (
        "java/security/Permission".into(),
        "name".into(),
        "Ljava/lang/String;".into(),
    );
    let Value::Reference(name) = instance.fields[&key] else {
        panic!("expected Permission.name to be a string");
    };
    assert_ne!(name, 0);
    assert!(strings::contents(&e, name).unwrap().is_empty());
}

#[test]
fn repeated_thread_initialization_preserves_objects_and_sequence_number() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let trace = reference(&e, "EMPTY_STACK_TRACE", TRACE);
    let permission = reference(&e, "SUBCLASS_IMPLEMENTATION_PERMISSION", PERMISSION);
    let key = ("threadSeqNumber".into(), "J".into());
    *e.java_methods
        .classes
        .get_mut(OWNER)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Long(42);
    let next = e.objects.next;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    assert_eq!(e.objects.next, next);
    assert_eq!(reference(&e, "EMPTY_STACK_TRACE", TRACE), trace);
    assert_eq!(
        reference(&e, "SUBCLASS_IMPLEMENTATION_PERMISSION", PERMISSION),
        permission
    );
    assert_eq!(e.java_methods.classes[OWNER].fields[&key], Value::Long(42));
}
