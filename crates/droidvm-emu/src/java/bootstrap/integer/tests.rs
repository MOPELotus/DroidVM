use crate::java::{
    arrays,
    classes::{initialize_engine, State},
    types,
    values::Value,
};
use crate::{Engine, Error};

const INTEGER: &str = "java/lang/Integer";
const NUMBER: &str = "java/lang/Number";
const STRINGS: &str = "[Ljava/lang/String;";

fn reference(e: &Engine, name: &str, descriptor: &str) -> u64 {
    let Value::Reference(object) =
        e.java_methods.classes[INTEGER].fields[&(name.into(), descriptor.into())]
    else {
        panic!("expected reference for Integer.{name}");
    };
    assert_ne!(object, 0, "Integer.{name}");
    object
}

#[test]
fn integer_initializes_number_and_reuses_the_primitive_int_mirror() {
    let mut e = Engine::new().unwrap();
    let primitive = types::resolve(&mut e, INTEGER, "I").unwrap();
    let boxed = types::resolve(&mut e, INTEGER, "Ljava/lang/Integer;").unwrap();
    assert_ne!(primitive, boxed);
    assert_eq!(e.java_methods.classes[INTEGER].state, State::Uninitialized);
    initialize_engine(&mut e, INTEGER, 1).unwrap();
    assert_eq!(reference(&e, "TYPE", "Ljava/lang/Class;"), primitive);
    let classes = &e.java_methods.classes;
    let integer = &classes[INTEGER];
    assert_eq!(
        integer.definition.parent.as_deref(),
        Some("Ljava/lang/Number;")
    );
    assert_eq!(
        integer.definition.interfaces,
        [
            "Ljava/lang/Comparable;",
            "Ljava/lang/constant/Constable;",
            "Ljava/lang/constant/ConstantDesc;",
        ]
    );
    assert_eq!(
        classes[NUMBER].definition.interfaces,
        ["Ljava/io/Serializable;"]
    );
    for name in ["java/lang/Object", NUMBER, INTEGER] {
        assert_eq!(classes[name].state, State::Initialized, "{name}");
    }
    for name in [
        "java/io/Serializable",
        "java/lang/Comparable",
        "java/lang/constant/Constable",
        "java/lang/constant/ConstantDesc",
        "java/lang/String",
    ] {
        assert_eq!(classes[name].state, State::Uninitialized, "{name}");
    }
    for (owner, uid) in [
        (NUMBER, -8_742_448_824_652_078_965),
        (INTEGER, 1_360_826_667_806_852_920),
    ] {
        assert_eq!(
            classes[owner].fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(uid)
        );
    }
    for (name, value) in [
        ("MIN_VALUE", i32::MIN),
        ("MAX_VALUE", i32::MAX),
        ("SIZE", 32),
        ("BYTES", 4),
    ] {
        assert_eq!(
            integer.fields[&(name.into(), "I".into())],
            Value::Int(value)
        );
    }
    assert!(integer.definition.fields.iter().any(|field| {
        field.name == "value"
            && field.descriptor == "I"
            && field.access_flags == 0x12
            && !field.is_static
    }));
    assert!(!integer.fields.contains_key(&("value".into(), "I".into())));
}

#[test]
fn digit_tables_cover_every_radix_character_and_two_digit_pair() {
    let mut e = Engine::new().unwrap();
    initialize_engine(&mut e, INTEGER, 1).unwrap();
    let digits = reference(&e, "digits", "[C");
    assert_eq!(arrays::descriptor(&e, digits), Some("[C"));
    let alphabet = "0123456789abcdefghijklmnopqrstuvwxyz";
    assert_eq!(arrays::length(&e, digits).unwrap(), alphabet.len());
    for (i, unit) in (0..).zip(alphabet.encode_utf16()) {
        assert_eq!(arrays::get_char(&e, digits, i).unwrap(), unit);
    }
    let tens = reference(&e, "DigitTens", "[B");
    let ones = reference(&e, "DigitOnes", "[B");
    assert_ne!(tens, ones);
    for id in [tens, ones] {
        assert_eq!(arrays::descriptor(&e, id), Some("[B"));
        assert_eq!(arrays::length(&e, id).unwrap(), 100);
    }
    let left = arrays::primitive_bytes(&e, tens).unwrap();
    let right = arrays::primitive_bytes(&e, ones).unwrap();
    for i in 0..100 {
        assert_eq!([left[i], right[i]], format!("{i:02}").as_bytes());
    }
}

#[test]
fn small_string_caches_start_empty_and_keep_independent_contents_across_reinitialization() {
    let mut e = Engine::new().unwrap();
    initialize_engine(&mut e, INTEGER, 1).unwrap();
    let negative = reference(&e, "SMALL_NEG_VALUES", STRINGS);
    let nonnegative = reference(&e, "SMALL_NONNEG_VALUES", STRINGS);
    assert_ne!(negative, nonnegative);
    for id in [negative, nonnegative] {
        assert_eq!(arrays::descriptor(&e, id), Some(STRINGS));
        assert_eq!(arrays::length(&e, id).unwrap(), 100);
        for i in 0..100 {
            assert_eq!(arrays::get_reference(&e, id, i).unwrap(), 0);
        }
    }
    let text = e.new_string("42").unwrap();
    arrays::put_reference(&mut e, nonnegative, 42, text).unwrap();
    let fields = e.java_methods.classes[INTEGER].fields.clone();
    let cursor = e.objects.next;
    initialize_engine(&mut e, INTEGER, 1).unwrap();
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.java_methods.classes[INTEGER].fields, fields);
    assert_eq!(arrays::get_reference(&e, nonnegative, 42).unwrap(), text);
    assert_eq!(arrays::get_reference(&e, negative, 42).unwrap(), 0);
}

#[test]
fn exhausted_object_arena_does_not_mark_integer_initialized_or_prevent_retry() {
    let mut e = Engine::new().unwrap();
    let primitive = types::resolve(&mut e, INTEGER, "I").unwrap();
    let cursor = e.objects.next;
    e.objects.next = u64::MAX;
    assert!(matches!(
        initialize_engine(&mut e, INTEGER, 1),
        Err(Error::Allocation(_))
    ));
    assert_eq!(e.java_methods.classes[INTEGER].state, State::Uninitialized);
    assert_eq!(e.java_methods.classes[NUMBER].state, State::Initialized);
    assert_eq!(e.java_methods.initialization_depth, 0);
    assert_eq!(e.objects.next, u64::MAX);
    e.objects.next = cursor;
    initialize_engine(&mut e, INTEGER, 1).unwrap();
    assert_eq!(e.java_methods.classes[INTEGER].state, State::Initialized);
    assert_eq!(reference(&e, "TYPE", "Ljava/lang/Class;"), primitive);
    let digits = reference(&e, "digits", "[C");
    assert_eq!(arrays::length(&e, digits).unwrap(), 36);
}
