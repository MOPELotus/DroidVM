//! Android 16 ART `runtime/jni/jni_internal.cc`, `FindFieldJNI` (resolved type).
use super::tests::{field, install, query};
use crate::java::{classes::State, values::Value};
use crate::{jni, stdio, strings, Engine, Error};

const HOLDER: &str = "pkg/Holder";

fn holder() -> Engine {
    let mut e = Engine::new().unwrap();
    install(
        &mut e,
        HOLDER,
        "java/lang/Object",
        &[],
        1,
        vec![field("local", "I", 1), field("shared", "I", 9)],
    );
    e
}

#[test]
fn both_field_lookups_return_null_and_describe_the_exact_art_error() {
    for (name, descriptor, is_static) in [("缺少🦀", "[I", false), ("missing", "J", true)] {
        let mut e = holder();
        e.set_ret(0xfeed).unwrap();
        assert_eq!(
            query(&mut e, HOLDER, name, descriptor, is_static).unwrap(),
            0
        );
        assert_eq!(e.java_methods.classes[HOLDER].state, State::Initialized);
        assert!(e.java_methods.field_ids.is_empty());
        assert_eq!(e.java_methods.field_keys, Vec::new());

        jni::call(&mut e, 228).unwrap();
        assert_eq!(e.reg(0).unwrap(), 1);
        jni::call(&mut e, 15).unwrap();
        let pending = e.reg(0).unwrap();
        assert_eq!(jni::pending(&e), Some(pending));
        let instance = &e.java_instances.values[&pending];
        assert_eq!(instance.class, "java/lang/NoSuchFieldError");
        let key = (
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        );
        let Value::Reference(text) = instance.fields[&key] else {
            panic!("expected a Throwable message reference");
        };
        let expected = format!(
            r#"no "{descriptor}" field "{name}" in class "Lpkg/Holder;" or its superclasses"#
        );
        assert_eq!(
            String::from_utf16(&strings::contents(&e, text).unwrap()).unwrap(),
            expected
        );
        assert_eq!(stdio::captured_stderr(&e), b"");
        jni::call(&mut e, 16).unwrap();
        assert_eq!(jni::pending(&e), Some(pending));
        assert_eq!(
            stdio::captured_stderr(&e),
            format!("java.lang.NoSuchFieldError: {expected}\n").as_bytes()
        );
    }
}

#[test]
fn pending_field_error_blocks_cached_and_new_ids_until_exception_clear() {
    let mut e = holder();
    let cached = query(&mut e, HOLDER, "local", "I", false).unwrap();
    assert_ne!(cached, 0);
    assert_eq!(query(&mut e, HOLDER, "missing", "I", true).unwrap(), 0);
    let original = jni::pending(&e).unwrap();
    for (name, is_static) in [("local", false), ("shared", true), ("other", false)] {
        assert!(matches!(
            query(&mut e, HOLDER, name, "I", is_static),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(original));
        assert_eq!(e.java_methods.field_ids.len(), 1);
        assert_eq!(e.java_methods.field_keys.len(), 1);
    }

    jni::call(&mut e, 17).unwrap();
    assert_eq!(jni::pending(&e), None);
    assert_eq!(query(&mut e, HOLDER, "local", "I", false).unwrap(), cached);
    let new = query(&mut e, HOLDER, "shared", "I", true).unwrap();
    assert_ne!(new, 0);
    assert_ne!(new, cached);
    assert_eq!(e.java_methods.field_ids.len(), 2);
    assert_eq!(e.java_methods.field_keys.len(), 2);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn unavailable_metadata_cannot_prove_field_absence() {
    let mut e = holder();
    for (owner, name, descriptor, is_static) in [
        ("missing/Owner", "value", "I", false),
        (HOLDER, "missing", "Lmissing/Type;", true),
        ("java/lang/String", "value", "[C", false),
        ("java/lang/String", "missing", "J", true),
    ] {
        assert!(query(&mut e, owner, name, descriptor, is_static).is_err());
        assert_eq!(jni::pending(&e), None);
        assert!(e.java_methods.field_ids.is_empty());
        assert_eq!(e.java_methods.field_keys, Vec::new());
    }
}
