//! Android 16 ART, `runtime/jni/jni_internal.cc` lines 734–765.
use crate::java::{
    classes::{RuntimeClass, State},
    constructors::throwable::no_such_method,
};
use crate::{jni, Engine, Error, RegisterARM64};
use droidvm_apk::dex::Class;

fn query(e: &mut Engine, slot: u32, first: u64, second: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, first)?;
    e.uc.reg_write(RegisterARM64::X2, second)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn hierarchy() -> (Engine, [u64; 5]) {
    let mut e = Engine::new().unwrap();
    for (name, parent, interface, flags) in [
        ("test/Root", "java/lang/Object", None, 0x601),
        ("test/Sub", "java/lang/Object", Some("test/Root"), 0x601),
        ("test/Base", "java/lang/Object", Some("test/Sub"), 1),
        ("test/Child", "test/Base", None, 1),
    ] {
        let class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: interface.into_iter().map(|i| format!("L{i};")).collect(),
            access_flags: flags,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        })
        .unwrap();
        e.java_methods.classes.insert(name.into(), class);
    }
    let mirrors = [
        "java/lang/Object",
        "test/Root",
        "test/Sub",
        "test/Base",
        "test/Child",
    ]
    .map(|name| e.intern_class(name).unwrap());
    (e, mirrors)
}

fn assert_uninitialized(e: &Engine) {
    for name in [
        "java/lang/Object",
        "test/Root",
        "test/Sub",
        "test/Base",
        "test/Child",
    ] {
        let class = &e.java_methods.classes[name];
        assert_eq!(class.state, State::Uninitialized);
        assert!(!class.static_values_applied);
    }
}

#[test]
fn superclass_is_direct_and_null_for_object_and_interfaces() {
    let (mut e, [object, root, sub, base, child]) = hierarchy();
    for (class, parent) in [
        (child, base),
        (base, object),
        (object, 0),
        (root, 0),
        (sub, 0),
    ] {
        assert_eq!(query(&mut e, 10, class, 0).unwrap(), parent);
    }
    assert_uninitialized(&e);
}

#[test]
fn assignability_runs_from_first_argument_to_second_including_inherited_interfaces() {
    let (mut e, [object, root, sub, base, child]) = hierarchy();
    for (source, target) in [
        (child, base),
        (child, root),
        (base, sub),
        (sub, root),
        (root, object),
    ] {
        assert_eq!(query(&mut e, 11, source, target).unwrap(), 1);
        assert_eq!(query(&mut e, 11, target, source).unwrap(), 0);
        assert_eq!(query(&mut e, 11, source, source).unwrap(), 1);
    }
    assert_uninitialized(&e);
}

#[test]
fn null_is_an_instance_of_every_known_reference_type_in_jni() {
    let (mut e, mirrors) = hierarchy();
    for class in mirrors {
        assert_eq!(query(&mut e, 32, 0, class).unwrap(), 1);
    }
    assert_uninitialized(&e);
}

#[test]
fn instance_queries_distinguish_class_mirrors_strings_and_constructed_objects() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("example").unwrap();
    let exception = no_such_method(&mut e, "missing").unwrap();
    let string = e.intern_class("java/lang/String").unwrap();
    let class = e.intern_class("java/lang/Class").unwrap();
    let sequence = e.intern_class("java/lang/CharSequence").unwrap();
    let throwable = e.intern_class("java/lang/Throwable").unwrap();
    for (value, target, expected) in [
        (string, class, 1),
        (string, string, 0),
        (text, string, 1),
        (text, sequence, 1),
        (text, class, 0),
        (exception, throwable, 1),
        (exception, string, 0),
    ] {
        assert_eq!(query(&mut e, 32, value, target).unwrap(), expected);
    }
}

#[test]
fn invalid_and_unresolved_mirrors_cannot_pass_identity_or_object_checks() {
    let (mut e, [object, ..]) = hierarchy();
    let missing = e.intern_class("test/Missing").unwrap();
    let text = e.new_string("test/Base").unwrap();
    let raw = e.new_object(0).unwrap();
    for invalid in [0, raw, text, missing] {
        for (slot, first, second) in [
            (10, invalid, 0),
            (11, invalid, invalid),
            (11, invalid, object),
            (11, object, invalid),
            (32, text, invalid),
        ] {
            assert!(query(&mut e, slot, first, second).is_err());
        }
    }
    assert!(query(&mut e, 32, raw, object).is_err());
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
    assert_uninitialized(&e);
}

#[test]
fn pending_throwable_is_preserved_when_queries_are_rejected() {
    let mut e = Engine::new().unwrap();
    let exception = no_such_method(&mut e, "missing").unwrap();
    let class = e.intern_class("java/lang/Throwable").unwrap();
    jni::raise(&mut e, exception).unwrap();
    for (slot, first, second) in [(10, class, 0), (11, class, class), (32, exception, class)] {
        assert!(query(&mut e, slot, first, second).is_err());
        assert_eq!(jni::pending(&e), Some(exception));
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn for_name_initializes_direct_classes_but_not_array_elements() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let caller = "java/lang/Class";
    let target = "java/util/ArrayList";
    let array = e.new_string("[Ljava.util.ArrayList;").unwrap();
    let name = e.new_string("java.util.ArrayList").unwrap();
    let slash = e.new_string(target).unwrap();
    let result = super::for_name(&mut e, caller, array).unwrap();
    assert_eq!(result, e.intern_class("[Ljava/util/ArrayList;").unwrap());
    assert_eq!(e.java_methods.classes[target].state, State::Uninitialized);
    let result = super::for_name(&mut e, caller, name).unwrap();
    assert_eq!(result, e.intern_class(target).unwrap());
    assert_eq!(e.java_methods.classes[target].state, State::Initialized);
    for (id, class) in [
        (0, "java/lang/NullPointerException"),
        (slash, "java/lang/ClassNotFoundException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = super::for_name(&mut e, caller, id)
        else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&object].class, class);
    }
}

#[test]
fn explicit_loader_alias_initializes_and_unknown_loader_is_rejected() {
    use super::super::bytecode::Register::{Reference, Word};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let name = Reference(e.new_string("java.util.ArrayList").unwrap());
    let loader = Reference(e.boot_class_loader().unwrap());
    let unloaded =
        super::explicit_for_name(&mut e, super::EXPLICIT, &[name, Word(0), loader]).unwrap();
    assert_eq!(
        e.java_methods.classes["java/util/ArrayList"].state,
        State::Uninitialized
    );
    assert!(super::explicit_for_name(&mut e, super::WITH_LOADER, &[name, name]).is_err());
    let active = super::explicit_for_name(&mut e, super::WITH_LOADER, &[name, loader]).unwrap();
    assert_eq!(unloaded, active);
    assert_eq!(
        e.java_methods.classes["java/util/ArrayList"].state,
        State::Initialized
    );
}
