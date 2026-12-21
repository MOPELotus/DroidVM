use super::*;
use crate::java::{
    classes::{RuntimeClass, State},
    source::Source,
};
use droidvm_apk::dex::{Class, Field, InitialValue, Method};
use std::sync::Arc;

fn install(
    e: &mut Engine,
    owner: &str,
    parent: &str,
    interfaces: &[&str],
    flags: u32,
    field_flags: Option<u32>,
) {
    let fields = field_flags
        .into_iter()
        .map(|flags| Field {
            name: "value".into(),
            descriptor: "I".into(),
            access_flags: flags,
            is_static: flags & 8 != 0,
            initial_value: (flags & 8 != 0).then_some(InitialValue::Int(42)),
            initial_value_explicit: flags & 8 != 0,
        })
        .collect();
    let mut class = RuntimeClass::new(Class {
        name: format!("L{owner};"),
        parent: Some(format!("L{parent};")),
        interfaces: interfaces.iter().map(|i| format!("L{i};")).collect(),
        access_flags: flags,
        static_values_offset: 0,
        fields,
        // An unavailable initializer would fail if lookup attempted execution.
        methods: vec![Method {
            name: "<clinit>".into(),
            descriptor: "()V".into(),
            access_flags: 8,
            code: None,
        }],
    })
    .unwrap();
    class.source = Some(Arc::new(
        Source::from_bytes("test.dex".into(), crate::java::tests::minimal_dex()).unwrap(),
    ));
    e.java_methods.classes.insert(owner.into(), class);
}
fn query(e: &mut Engine, owner: &str, name: &str) -> Result<u64, Error> {
    let mirror = e.intern_class(owner)?;
    let name = e.new_string(name)?;
    public_field(e, mirror, name)
}
#[test]
fn own_static_and_instance_identity_and_independent_access() {
    for flags in [1, 9] {
        let mut e = Engine::new().unwrap();
        install(&mut e, "test/C", "java/lang/Object", &[], 1, Some(flags));
        let a = query(&mut e, "test/C", "value").unwrap();
        let b = query(&mut e, "test/C", "value").unwrap();
        assert_ne!(a, b);
        let key = &e.java_methods.reflected_fields[&a];
        assert_eq!(
            (&*key.owner, &*key.name, &*key.descriptor, key.is_static),
            ("test/C", "value", "I", flags & 8 != 0)
        );
        let object = &e.java_instances.values[&a];
        assert_eq!(object.class, "java/lang/reflect/Field");
        assert!(!object.constructed_owners.contains(EXEC));
        assert_eq!(
            object.fields[&(
                "java/lang/reflect/Field".into(),
                "declaringClass".into(),
                CLASS.into()
            )],
            Value::Reference(e.classes["test/C"])
        );
        assign(&mut e, a, ACCESS, "override", "Z", Value::Boolean(true)).unwrap();
        assert_eq!(
            e.java_instances.values[&b].fields[&(ACCESS.into(), "override".into(), "Z".into())],
            Value::Boolean(false)
        );
        assert_eq!(e.java_methods.classes["test/C"].state, State::Uninitialized);
        assert!(!e.java_methods.classes["test/C"].static_values_applied);
        assert_eq!(
            e.java_methods.classes["test/C"]
                .fields
                .get(&("value".into(), "I".into())),
            if flags & 8 != 0 {
                Some(&Value::Int(0))
            } else {
                None
            }
        );
    }
}
#[test]
fn private_shadow_continues_to_parent() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/P", "java/lang/Object", &[], 1, Some(9));
    install(&mut e, "test/C", "test/P", &[], 1, Some(10));
    let id = query(&mut e, "test/C", "value").unwrap();
    assert_eq!(e.java_methods.reflected_fields[&id].owner, "test/P");
}
#[test]
fn interfaces_precede_parent_and_preserve_declaration_order() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/I", "java/lang/Object", &[], 0x601, Some(25));
    install(&mut e, "test/J", "java/lang/Object", &[], 0x601, Some(25));
    install(
        &mut e,
        "test/Sub",
        "java/lang/Object",
        &["test/I"],
        0x601,
        None,
    );
    install(&mut e, "test/P", "java/lang/Object", &[], 1, Some(9));
    for interfaces in [&["test/Sub", "test/J"][..], &["test/J", "test/Sub"][..]] {
        install(&mut e, "test/C", "test/P", interfaces, 1, None);
        let id = query(&mut e, "test/C", "value").unwrap();
        assert_eq!(
            e.java_methods.reflected_fields[&id].owner,
            if interfaces[0] == "test/J" {
                "test/J"
            } else {
                "test/I"
            }
        );
    }
}
#[test]
fn absence_and_null_are_typed_java_exceptions() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/C", "java/lang/Object", &[], 1, None);
    let Err(Error::UncaughtJavaException { object }) = query(&mut e, "test/C", "missing") else {
        panic!("expected missing field exception")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NoSuchFieldException"
    );
    let Value::Reference(message) = e.java_instances.values[&object].fields[&(
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    )] else {
        panic!()
    };
    assert_eq!(
        String::from_utf16(&crate::strings::contents(&e, message).unwrap()).unwrap(),
        "missing"
    );
    let mirror = e.intern_class("test/C").unwrap();
    let Err(Error::UncaughtJavaException { object }) = public_field(&mut e, mirror, 0) else {
        panic!("expected null")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
}
#[test]
fn metadata_gaps_and_load_failure_remain_engine_errors() {
    let mut e = Engine::new().unwrap();
    assert!(matches!(
        query(&mut e, "java/lang/String", "missing"),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    install(&mut e, "test/C", "test/Unavailable", &[], 1, None);
    let err = query(&mut e, "test/C", "missing").unwrap_err();
    assert!(!matches!(err, Error::UncaughtJavaException { .. }));
    e.java_methods.classes.get_mut("test/C").unwrap().source = None;
    assert!(matches!(
        query(&mut e, "test/C", "value"),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}
#[test]
fn lookup_does_not_run_throwing_class_initializer() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/C", "java/lang/Object", &[], 1, Some(9));
    let class = e.java_methods.classes.get_mut("test/C").unwrap();
    Arc::make_mut(&mut class.definition).methods[0].code = Some(droidvm_apk::dex::Code {
        registers: 1,
        incoming: 0,
        outgoing: 0,
        tries: 0,
        exceptions: None,
        units: vec![0x0012, 0x0027], // const/4 v0, 0; throw v0
    });
    query(&mut e, "test/C", "value").unwrap();
    assert_eq!(e.java_methods.classes["test/C"].state, State::Uninitialized);
    assert!(!e.java_methods.classes["test/C"].static_values_applied);
    // Control: active use really does execute this initializer and throw.
    let tid = e.current_tid;
    assert!(matches!(
        classes::initialize_engine(&mut e, "test/C", tid),
        Err(Error::UncaughtJavaException { .. })
    ));
}

#[test]
fn declared_fields_include_nonpublic_shadows_with_independent_access() {
    for flags in [0, 2, 4, 10] {
        let mut e = Engine::new().unwrap();
        install(&mut e, "test/P", "java/lang/Object", &[], 1, Some(1));
        install(&mut e, "test/C", "test/P", &[], 1, Some(flags));
        let mirror = e.intern_class("test/C").unwrap();
        let name = e.new_string("value").unwrap();
        let first = declared_field(&mut e, mirror, name).unwrap();
        let second = declared_field(&mut e, mirror, name).unwrap();
        let key = &e.java_methods.reflected_fields[&first];
        assert_eq!(key.owner, "test/C");
        assert_eq!(key.is_static, flags & 8 != 0);
        assert!(!access(&e, first).unwrap());
        set_access(&mut e, first, true).unwrap();
        assert!(access(&e, first).unwrap());
        assert!(!access(&e, second).unwrap());
        assert_eq!(e.java_methods.classes["test/C"].state, State::Uninitialized);
    }
}

#[test]
fn declared_fields_never_search_ancestors_or_publish_bootstrap_internals() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/I", "java/lang/Object", &[], 0x601, Some(25));
    install(&mut e, "test/P", "java/lang/Object", &[], 1, Some(1));
    install(&mut e, "test/C", "test/P", &["test/I"], 1, None);
    let mirror = e.intern_class("test/C").unwrap();
    let name = e.new_string("value").unwrap();
    for (arg, expected) in [
        (name, "java/lang/NoSuchFieldException"),
        (0, "java/lang/NullPointerException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = declared_field(&mut e, mirror, arg)
        else {
            panic!("expected {expected}")
        };
        assert_eq!(e.java_instances.values[&object].class, expected);
    }
    let object = e.intern_class("java/lang/Object").unwrap();
    let shadow = e.new_string("shadow$_klass_").unwrap();
    assert!(matches!(
        declared_field(&mut e, object, shadow),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}

#[test]
fn field_override_never_permits_unconstructed_receivers_or_final_writes() {
    use crate::java::instances;
    for flags in [2, 18] {
        let mut e = Engine::new().unwrap();
        install(&mut e, "test/C", "java/lang/Object", &[], 1, Some(flags));
        let class = e.java_methods.classes.get_mut("test/C").unwrap();
        Arc::make_mut(&mut class.definition).methods.clear();
        let receiver = instances::allocate(&mut e, "test/C", "Ltest/C;").unwrap();
        let mirror = e.intern_class("test/C").unwrap();
        let name = e.new_string("value").unwrap();
        let field = declared_field(&mut e, mirror, name).unwrap();
        assert!(matches!(
            instance_field(&mut e, field, receiver, None),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        set_access(&mut e, field, true).unwrap();
        assert!(matches!(
            instance_field(&mut e, field, receiver, None),
            Err(Error::InvalidJavaField(_))
        ));
        e.java_instances
            .values
            .get_mut(&receiver)
            .unwrap()
            .construction = instances::Construction::Complete;
        let value = crate::java::boxed::box_word(&mut e, 17).unwrap();
        let result = instance_field(&mut e, field, receiver, Some(value));
        if flags == 2 {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
        }
        let key = ("test/C".into(), "value".into(), "I".into());
        assert_eq!(
            e.java_instances.values[&receiver].fields[&key],
            Value::Int(if flags == 2 { 17 } else { 0 })
        );
    }
}

#[test]
fn declared_members_exclude_inheritance_and_do_not_initialize_classes() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "test/P", "java/lang/Object", &[], 1, Some(9));
    install(&mut e, "test/C", "test/P", &[], 1, Some(2));
    let child = e.intern_class("test/C").unwrap();
    let fields = declared_members(&mut e, child, Members::Fields).unwrap();
    assert_eq!(arrays::length(&e, fields).unwrap(), 1);
    let field = arrays::get_reference(&e, fields, 0).unwrap();
    assert_eq!(e.java_methods.reflected_fields[&field].owner, "test/C");
    let ctors = declared_members(&mut e, child, Members::Constructors).unwrap();
    assert_eq!(arrays::length(&e, ctors).unwrap(), 0);
    assert_eq!(e.java_methods.classes["test/C"].state, State::Uninitialized);
    let object = e.intern_class("java/lang/Object").unwrap();
    let primitive = types::resolve(&mut e, "test/C", "I").unwrap();
    let array = types::resolve(&mut e, "test/C", "[Ltest/C;").unwrap();
    for constructors in [
        Members::Fields,
        Members::Constructors,
        Members::PublicConstructors,
    ] {
        let root = declared_members(&mut e, object, constructors);
        if constructors == Members::Fields {
            assert!(matches!(root, Err(Error::JavaLinkingUnavailable(_))));
        } else {
            assert_eq!(arrays::length(&e, root.unwrap()).unwrap(), 1);
        }
        for ty in [primitive, array] {
            let empty = declared_members(&mut e, ty, constructors).unwrap();
            assert_eq!(arrays::length(&e, empty).unwrap(), 0);
        }
    }
}

#[test]
fn static_fields_initialize_on_access_ignore_receiver_and_refuse_final_writes() {
    use crate::java::{boxed, bytecode::Returned};
    for flags in [10, 26] {
        let mut e = Engine::new().unwrap();
        install(&mut e, "test/C", "java/lang/Object", &[], 1, Some(flags));
        let class = e.java_methods.classes.get_mut("test/C").unwrap();
        Arc::make_mut(&mut class.definition).methods.clear();
        let mirror = e.intern_class("test/C").unwrap();
        let name = e.new_string("value").unwrap();
        let field = declared_field(&mut e, mirror, name).unwrap();
        assert!(instance_field(&mut e, field, 0, None).is_err());
        assert_eq!(e.java_methods.classes["test/C"].state, State::Uninitialized);
        set_access(&mut e, field, true).unwrap();
        let Returned::Reference(initial) = instance_field(&mut e, field, 0, None).unwrap() else {
            panic!()
        };
        assert_eq!(e.java_methods.classes["test/C"].state, State::Initialized);
        assert_eq!(boxed::int_value(&mut e, initial).unwrap(), 42);
        let value = boxed::box_word(&mut e, 17).unwrap();
        let result = instance_field(&mut e, field, name, Some(value));
        assert_eq!(result.is_ok(), flags == 10);
        assert_eq!(
            e.java_methods.classes["test/C"].fields[&("value".into(), "I".into())],
            Value::Int(if flags == 10 { 17 } else { 42 })
        );
    }
}

#[test]
fn reflected_double_boxes_preserve_raw_bits_and_accept_widened_integers() {
    use crate::java::{boxed, bytecode::Returned, fields::Operand, Type};
    let mut e = Engine::new().unwrap();
    for bits in [(-0.0f64).to_bits(), 0x7ff8_0000_0000_0001] {
        let value = box_result(&mut e, Returned::Wide(bits), Some(&Type::Primitive(b'D'))).unwrap();
        assert_eq!(
            field_operand(&mut e, "D", value).unwrap(),
            Operand::Wide(bits)
        );
    }
    let value = boxed::box_word(&mut e, (-17i32) as u32).unwrap();
    assert_eq!(
        field_operand(&mut e, "D", value).unwrap(),
        Operand::Wide((-17.0f64).to_bits())
    );
}

#[test]
fn bootstrap_field_metadata_does_not_grant_private_access_or_prove_absence() {
    let mut e = Engine::new().unwrap();
    for (owner, name) in [
        ("android/app/ContextImpl", "mOuterContext"),
        ("android/app/LoadedApk", "mActivityThread"),
    ] {
        let mirror = e.intern_class(owner).unwrap();
        let member = e.new_string(name).unwrap();
        let field = declared_field(&mut e, mirror, member).unwrap();
        assert!(!access(&e, field).unwrap());
        assert!(matches!(
            instance_field(&mut e, field, 0, None),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        let missing = e.new_string("missing").unwrap();
        assert!(matches!(
            declared_field(&mut e, mirror, missing),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}
