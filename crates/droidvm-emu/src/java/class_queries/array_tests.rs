//! Android 16 ART, `runtime/jni/jni_internal.cc`, lines 734–765.
use crate::java::{
    arrays,
    classes::{RuntimeClass, State},
    types,
};
use crate::{jni, Engine, RegisterARM64};
use droidvm_apk::dex::Class;

fn attached() -> Engine {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    e
}

fn mirror(e: &mut Engine, descriptor: &str) -> u64 {
    types::resolve(e, "Caller", descriptor).unwrap()
}

fn query(e: &mut Engine, slot: u32, first: u64, second: u64) -> u64 {
    let (env, _) = jni::install_env(e).unwrap();
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, first).unwrap();
    e.uc.reg_write(RegisterARM64::X2, second).unwrap();
    jni::validate_env(e).unwrap();
    jni::call(e, slot).unwrap();
    e.reg(0).unwrap()
}

#[test]
fn all_array_ranks_have_object_as_superclass_and_implement_both_marker_interfaces() {
    let mut e = attached();
    let root = mirror(&mut e, "Ljava/lang/Object;");
    let cloneable = mirror(&mut e, "Ljava/lang/Cloneable;");
    let serializable = mirror(&mut e, "Ljava/io/Serializable;");
    for desc in ["[I", "[[D", "[Ljava/lang/String;", "[[[Ljava/lang/String;"] {
        let array = arrays::allocate(&mut e, "Caller", desc, 1).unwrap();
        let class = mirror(&mut e, desc);
        assert_eq!(query(&mut e, 10, class, 0), root);
        for target in [root, cloneable, serializable] {
            // JNI tests the cast from argument 1 to argument 2.
            assert_eq!(query(&mut e, 11, class, target), 1);
            assert_eq!(query(&mut e, 11, target, class), 0);
            assert_eq!(query(&mut e, 32, array, target), 1);
        }
    }
    for name in [
        "java/lang/Object",
        "java/lang/String",
        "java/lang/Cloneable",
        "java/io/Serializable",
    ] {
        assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
    }
}

#[test]
fn array_covariance_applies_to_reference_components_but_does_not_widen_primitives() {
    let mut e = attached();
    for (from, to, expected) in [
        ("[I", "[I", 1),
        ("[I", "[J", 0),
        ("[I", "[Ljava/lang/Object;", 0),
        ("[[I", "[Ljava/lang/Object;", 1),
        ("[[I", "[Ljava/lang/Cloneable;", 1),
        ("[[I", "[Ljava/io/Serializable;", 1),
        ("[[I", "[[Ljava/lang/Object;", 0),
        ("[[I", "[[J", 0),
        ("[[Ljava/lang/String;", "[[Ljava/lang/Object;", 1),
        ("[[Ljava/lang/Object;", "[[Ljava/lang/String;", 0),
    ] {
        let array = arrays::allocate(&mut e, "Caller", from, 0).unwrap();
        let source = mirror(&mut e, from);
        let target = mirror(&mut e, to);
        assert_eq!(
            query(&mut e, 11, source, target),
            expected,
            "{from} -> {to}"
        );
        assert_eq!(query(&mut e, 32, array, target), expected, "{from} -> {to}");
    }
}

#[test]
fn primitive_types_have_no_superclass_and_only_match_their_own_type() {
    let mut e = attached();
    let root = mirror(&mut e, "Ljava/lang/Object;");
    let primitives = ["Z", "B", "C", "S", "I", "J", "F", "D", "V"].map(|d| mirror(&mut e, d));
    for (i, source) in primitives.iter().copied().enumerate() {
        assert!(super::is_primitive(&mut e, source).unwrap());
        assert_eq!(query(&mut e, 10, source, 0), 0);
        assert_eq!(query(&mut e, 11, source, root), 0);
        assert_eq!(query(&mut e, 11, root, source), 0);
        for (j, target) in primitives.iter().copied().enumerate() {
            assert_eq!(query(&mut e, 11, source, target), u64::from(i == j));
        }
    }
}

#[test]
fn single_letter_reference_class_does_not_alias_the_primitive_descriptor() {
    let mut e = attached();
    let class = Class {
        name: "LI;".into(),
        parent: Some("Ljava/lang/Object;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![],
    };
    e.java_methods
        .classes
        .insert("I".into(), RuntimeClass::new(class).unwrap());
    let root = mirror(&mut e, "Ljava/lang/Object;");
    let primitive = mirror(&mut e, "I");
    let reference = mirror(&mut e, "LI;");
    assert_ne!(primitive, reference);
    assert!(!super::is_primitive(&mut e, reference).unwrap());
    let array = mirror(&mut e, "[I");
    assert!(!super::is_primitive(&mut e, array).unwrap());
    assert_eq!(query(&mut e, 10, reference, 0), root);
    assert_eq!(query(&mut e, 11, reference, root), 1);
    assert_eq!(query(&mut e, 11, reference, primitive), 0);
    assert_eq!(query(&mut e, 11, primitive, reference), 0);
    let primitive_array = mirror(&mut e, "[I");
    let reference_array = mirror(&mut e, "[LI;");
    assert_eq!(query(&mut e, 11, primitive_array, reference_array), 0);
    assert_eq!(query(&mut e, 11, reference_array, primitive_array), 0);
    assert_eq!(e.java_methods.classes["I"].state, State::Uninitialized);
}

#[test]
fn primitive_mirrors_are_class_objects_and_null_satisfies_jni_instance_checks() {
    let mut e = attached();
    let class = mirror(&mut e, "Ljava/lang/Class;");
    let root = mirror(&mut e, "Ljava/lang/Object;");
    for desc in ["I", "V", "[I", "[[Ljava/lang/String;"] {
        let id = mirror(&mut e, desc);
        assert_eq!(query(&mut e, 32, id, class), 1);
        assert_eq!(query(&mut e, 32, id, root), 1);
        assert_eq!(query(&mut e, 32, id, id), 0);
        assert_eq!(query(&mut e, 32, 0, id), 1);
    }
    assert_eq!(query(&mut e, 32, 0, class), 1);
    assert_eq!(
        e.java_methods.classes["java/lang/Class"].state,
        State::Uninitialized
    );
}
