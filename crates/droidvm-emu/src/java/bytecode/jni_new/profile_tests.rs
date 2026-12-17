//! JNI construction from Android bootstrap declarations without an application APK.
use super::tests::{dispatch, lookup};
use crate::java::{arrays, classes::State, instances::Construction, values::Value};
use crate::{jni, Engine, Error};
use std::collections::HashSet;

const ATOMIC: &str = "java/util/concurrent/atomic/AtomicBoolean";
const LIST: &str = "java/util/ArrayList";
const ELEMENTS: &str = "[Ljava/lang/Object;";

fn constructor(e: &mut Engine, owner: &str, descriptor: &str) -> (u64, u64) {
    let class = e.intern_class(owner).unwrap();
    let id = lookup(e, class, descriptor).unwrap();
    assert_ne!(id, 0);
    assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
    assert_eq!(lookup(e, class, descriptor).unwrap(), id);
    assert_eq!(jni::pending(e), None);
    (class, id)
}

fn boolean_arguments(e: &mut Engine, value: bool) -> [(u32, u64); 3] {
    // The stack-only va_list reads a promoted int. A jvalue reads the low byte.
    let word = u64::from(value);
    let argument = e.alloc_data(8, 8).unwrap();
    e.write_u64(argument, word).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, argument).unwrap();
    [(28, word), (29, list), (30, argument)]
}

#[test]
fn new_atomic_boolean_initializes_the_value_and_completes_each_fresh_receiver() {
    let mut e = Engine::new().unwrap();
    let (class, id) = constructor(&mut e, ATOMIC, "(Z)V");
    let mut seen = HashSet::new();
    for value in [false, true] {
        for (slot, arg) in boolean_arguments(&mut e, value) {
            let object = dispatch(&mut e, slot, class, id, arg).unwrap();
            assert!(seen.insert(object));
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, ATOMIC);
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.constructed_owners.len(), 2);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(instance.constructed_owners.contains(ATOMIC));
            assert_eq!(
                instance.fields[&(ATOMIC.into(), "value".into(), "I".into())],
                Value::Int(i32::from(value))
            );
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn new_array_list_constructs_the_hierarchy_and_shares_the_default_empty_array() {
    let mut e = Engine::new().unwrap();
    let (class, id) = constructor(&mut e, LIST, "()V");
    let fields = &e.java_methods.classes[LIST].fields;
    let Value::Reference(shared) =
        fields[&("DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(), ELEMENTS.into())]
    else {
        panic!("missing ArrayList default storage");
    };
    assert_eq!(arrays::descriptor(&e, shared), Some(ELEMENTS));
    assert_eq!(arrays::length(&e, shared).unwrap(), 0);
    assert_ne!(
        fields[&("EMPTY_ELEMENTDATA".into(), ELEMENTS.into())],
        Value::Reference(shared)
    );
    let mut seen = HashSet::new();
    for slot in 28..=30 {
        let object = dispatch(&mut e, slot, class, id, 0).unwrap();
        assert!(seen.insert(object));
        let instance = &e.java_instances.values[&object];
        assert_eq!(instance.class, LIST);
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 4);
        for owner in [
            "java/lang/Object",
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            LIST,
        ] {
            assert!(instance.constructed_owners.contains(owner));
        }
        assert_eq!(
            instance.fields[&(LIST.into(), "elementData".into(), ELEMENTS.into())],
            Value::Reference(shared)
        );
        for (owner, name) in [(LIST, "size"), ("java/util/AbstractList", "modCount")] {
            assert_eq!(
                instance.fields[&(owner.into(), name.into(), "I".into())],
                Value::Int(0)
            );
        }
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn new_object_rejects_a_constructor_from_another_class_before_allocation() {
    let mut e = Engine::new().unwrap();
    let (atomic, boolean_ctor) = constructor(&mut e, ATOMIC, "(Z)V");
    let (list, list_ctor) = constructor(&mut e, LIST, "()V");
    assert_ne!(boolean_ctor, list_ctor);
    for (slot, arg) in boolean_arguments(&mut e, true) {
        for (class, id) in [(list, boolean_ctor), (atomic, list_ctor)] {
            assert!(matches!(
                dispatch(&mut e, slot, class, id, arg),
                Err(Error::InvalidJavaMethod(_))
            ));
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn application_context_is_unattached_and_can_be_wrapped_via_jni() {
    let mut e = Engine::new().unwrap();
    let wrapper = "android/content/ContextWrapper";
    let (class, id) = constructor(&mut e, "android/app/Application", "()V");
    let app = dispatch(&mut e, 28, class, id, 0).unwrap();
    let key = (
        wrapper.into(),
        "mBase".into(),
        "Landroid/content/Context;".into(),
    );
    assert_eq!(
        e.java_instances.values[&app].fields[&key],
        Value::Reference(0)
    );
    let (class, id) = constructor(&mut e, wrapper, "(Landroid/content/Context;)V");
    let outer = dispatch(&mut e, 28, class, id, app).unwrap();
    assert_eq!(
        e.java_instances.values[&outer].fields[&key],
        Value::Reference(app)
    );
    let bad = e.new_string("wrong class").unwrap();
    assert!(dispatch(&mut e, 28, class, id, bad).is_err());
}

#[test]
fn collection_constructor_copies_live_prefix_and_distinguishes_empty_storage() {
    use crate::java::array_list;
    let mut e = Engine::new().unwrap();
    let (class, ctor) = constructor(&mut e, LIST, "(Ljava/util/Collection;)V");
    let source = array_list::new(&mut e).unwrap();
    let empty = dispatch(&mut e, 28, class, ctor, source).unwrap();
    let data = |e: &Engine, id| {
        let Value::Reference(array) = e.java_instances.values[&id].fields
            [&(LIST.into(), "elementData".into(), ELEMENTS.into())]
        else {
            panic!()
        };
        array
    };
    assert_ne!(data(&e, empty), data(&e, source));
    array_list::append(&mut e, empty, 0).unwrap();
    assert_eq!(arrays::length(&e, data(&e, empty)).unwrap(), 1);
    let item = e.new_string("item").unwrap();
    for value in [item, 0, item] {
        array_list::append(&mut e, source, value).unwrap();
    }
    let copy = dispatch(&mut e, 28, class, ctor, source).unwrap();
    assert_ne!(data(&e, copy), data(&e, source));
    assert_eq!(arrays::length(&e, data(&e, copy)).unwrap(), 3);
    assert_eq!(
        e.java_instances.values[&copy].fields[&(
            "java/util/AbstractList".into(),
            "modCount".into(),
            "I".into()
        )],
        Value::Int(0)
    );
    let original = data(&e, source);
    arrays::put_reference(&mut e, original, 0, 0).unwrap();
    assert_eq!(array_list::contents(&e, copy).unwrap(), [item, 0, item]);
    assert!(dispatch(&mut e, 28, class, ctor, item).is_err());
    assert_eq!(dispatch(&mut e, 28, class, ctor, 0).unwrap(), 0);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/NullPointerException")
    );
}
