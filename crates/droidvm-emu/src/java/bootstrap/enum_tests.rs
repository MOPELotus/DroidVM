//! Android 16 `File.PathStatus` constants and the `ClassValue` created by `Enum.<clinit>`.
use crate::java::{
    arrays,
    classes::{self, State},
    instances::{Construction, Instance},
    values::Value,
};
use crate::{strings, Engine};

const STATUS: &str = "java/io/File$PathStatus";
const ENUM: &str = "java/lang/Enum";
const CV: &str = "java/lang/ClassValue";
const ATOMIC: &str = "java/util/concurrent/atomic/AtomicInteger";
const VERSION: &str = "java/lang/ClassValue$Version";
const ENTRY: &str = "java/lang/ClassValue$Entry";
const REFERENCE: &str = "java/lang/ref/Reference";

fn reference(value: &Value) -> u64 {
    let Value::Reference(id) = value else {
        panic!("expected reference");
    };
    assert_ne!(*id, 0);
    *id
}

fn static_ref(e: &Engine, owner: &str, name: &str, ty: &str) -> u64 {
    reference(&e.java_methods.classes[owner].fields[&(name.into(), ty.into())])
}

fn completed<'a>(e: &'a Engine, id: u64, class: &str) -> &'a Instance {
    assert_eq!(
        e.java_methods.classes[class].state,
        State::Initialized,
        "{class}"
    );
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.class, class);
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.constructed_owners.contains(class));
    instance
}

fn field<'a>(obj: &'a Instance, owner: &str, name: &str, ty: &str) -> &'a Value {
    &obj.fields[&(owner.into(), name.into(), ty.into())]
}

fn check_status(e: &Engine) -> [u64; 3] {
    let values_type = "[Ljava/io/File$PathStatus;";
    let array = static_ref(e, STATUS, "$VALUES", values_type);
    assert_eq!(arrays::descriptor(e, array), Some(values_type));
    assert_eq!(arrays::length(e, array).unwrap(), 2);
    let ids =
        ["INVALID", "CHECKED"].map(|name| static_ref(e, STATUS, name, "Ljava/io/File$PathStatus;"));
    assert_ne!(ids[0], ids[1]);
    for (ordinal, (id, expected)) in ids.into_iter().zip(["INVALID", "CHECKED"]).enumerate() {
        let ordinal = ordinal as i32;
        assert_eq!(arrays::get_reference(e, array, ordinal).unwrap(), id);
        let constant = completed(e, id, STATUS);
        assert!(constant.constructed_owners.contains(ENUM));
        let name = reference(field(constant, ENUM, "name", "Ljava/lang/String;"));
        assert_eq!(
            String::from_utf16(&strings::contents(e, name).unwrap()).unwrap(),
            expected
        );
        assert_eq!(field(constant, ENUM, "ordinal", "I"), &Value::Int(ordinal));
    }
    [array, ids[0], ids[1]]
}

fn counter(e: &Engine) -> u64 {
    static_ref(
        e,
        CV,
        "nextHashCode",
        "Ljava/util/concurrent/atomic/AtomicInteger;",
    )
}

fn check_shared_constants(e: &Engine, previous: i32) -> [u64; 5] {
    let shared = static_ref(e, ENUM, "sharedConstants", "Ljava/lang/ClassValue;");
    let object = completed(e, shared, "java/lang/Enum$1");
    assert!(object.constructed_owners.contains(CV));
    let next = counter(e);
    assert_eq!(
        field(completed(e, next, ATOMIC), ATOMIC, "value", "I"),
        &Value::Int(previous.wrapping_add(0x61c8_8647))
    );
    assert_eq!(
        field(object, CV, "hashCodeForCache", "I"),
        &Value::Int(previous & 0x3fff_ffff)
    );

    let identity = reference(field(
        object,
        CV,
        "identity",
        "Ljava/lang/ClassValue$Identity;",
    ));
    completed(e, identity, "java/lang/ClassValue$Identity");
    let version = reference(field(
        object,
        CV,
        "version",
        "Ljava/lang/ClassValue$Version;",
    ));
    let current = completed(e, version, VERSION);
    assert_eq!(
        field(current, VERSION, "classValue", "Ljava/lang/ClassValue;"),
        &Value::Reference(shared)
    );
    let promise = reference(field(
        current,
        VERSION,
        "promise",
        "Ljava/lang/ClassValue$Entry;",
    ));
    let entry = completed(e, promise, ENTRY);
    assert!(entry
        .constructed_owners
        .contains("java/lang/ref/WeakReference"));
    assert!(entry.constructed_owners.contains(REFERENCE));
    assert_eq!(
        field(entry, REFERENCE, "referent", "Ljava/lang/Object;"),
        &Value::Reference(version)
    );
    assert_eq!(
        field(entry, ENTRY, "value", "Ljava/lang/Object;"),
        &Value::Reference(promise)
    );
    [shared, next, identity, version, promise]
}

#[test]
fn path_status_initializes_its_constants_and_enum_cache_only_once() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, STATUS, 1).unwrap();
    let status = check_status(&e);
    let cache = check_shared_constants(&e, 0);
    let cursor = e.objects.next;
    for name in [STATUS, ENUM, CV] {
        classes::initialize_engine(&mut e, name, 1).unwrap();
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(check_status(&e), status);
    assert_eq!(check_shared_constants(&e, 0), cache);
    assert_eq!(e.java_methods.initialization_depth, 0);
}

#[test]
fn enum_cache_masks_the_previous_hash_and_wraps_the_atomic_increment() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, CV, 1).unwrap();
    // Model a counter already advanced by an earlier ClassValue allocation.
    let previous = 0x61c8_8647;
    let next = counter(&e);
    e.java_instances
        .values
        .get_mut(&next)
        .unwrap()
        .fields
        .insert(
            (ATOMIC.into(), "value".into(), "I".into()),
            Value::Int(previous),
        );
    classes::initialize_engine(&mut e, STATUS, 1).unwrap();
    assert_eq!(counter(&e), next);
    check_shared_constants(&e, previous);
}
