use super::*;
use crate::java::{
    classes::RuntimeClass,
    instances::{self, Construction},
};
use crate::Engine;
fn source() -> super::super::super::source::Source {
    let mut b = super::super::super::tests::minimal_dex();
    for (i, text) in [(2, "Z"), (3, "equals")] {
        let offset = b.len() as u32;
        b[112 + i * 4..116 + i * 4].copy_from_slice(&offset.to_le_bytes());
        b.push(text.len() as u8);
        b.extend_from_slice(text.as_bytes());
        b.push(0);
    }
    while b.len() % 4 != 0 {
        b.push(0);
    }
    let shorty = b.len() as u32;
    b.extend_from_slice(&[2, b'Z', b'L', 0]);
    let strings = b.len() as u32;
    let old = b[112..128].to_vec();
    b.extend_from_slice(&old);
    b.extend_from_slice(&shorty.to_le_bytes());
    b[56..60].copy_from_slice(&5_u32.to_le_bytes());
    b[60..64].copy_from_slice(&strings.to_le_bytes());
    b[140..144].copy_from_slice(&4_u32.to_le_bytes());
    let params = b.len() as u32;
    b.extend_from_slice(&1_u32.to_le_bytes());
    b.extend_from_slice(&1_u16.to_le_bytes());
    b[148..152].copy_from_slice(&params.to_le_bytes());
    b[152..154].copy_from_slice(&1_u16.to_le_bytes());
    while b.len() % 4 != 0 {
        b.push(0);
    }
    let fields = b.len() as u32;
    b.extend_from_slice(&[0, 0, 2, 0, 3, 0, 0, 0]);
    b[80..84].copy_from_slice(&1_u32.to_le_bytes());
    b[84..88].copy_from_slice(&fields.to_le_bytes());
    let size = b.len() as u32;
    b[32..36].copy_from_slice(&size.to_le_bytes());
    super::super::super::source::Source::from_bytes("equals.dex".into(), b).unwrap()
}
fn run(e: &mut Engine, a: u64, b: u64) -> Result<Returned, Error> {
    let mut m = ordinary(
        "(Ljava/lang/Object;Ljava/lang/Object;)Z",
        2,
        2,
        &[
            0x0039, 8, 0x0139, 4, 0x1012, 0x0728, 0x0012, 0x0528, 0x206e, 0, 0x0010, 0x000a, 0x000f,
        ],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    execute_static(
        "Example",
        &m,
        Some(&source()),
        &[Register::Reference(a), Register::Reference(b)],
        Some(e),
    )
}
fn object(e: &mut Engine, class: &str) -> u64 {
    let id = instances::allocate(e, "Example", &format!("L{class};")).unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}
#[test]
fn are_equal_identity_and_null_paths() {
    let mut e = Engine::new().unwrap();
    let a = object(&mut e, "java/lang/Object");
    let b = object(&mut e, "java/lang/Object");
    for (a, b, result) in [(0, 0, 1), (0, a, 0), (a, 0, 0), (a, a, 1), (a, b, 0)] {
        assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(result));
    }
}
#[test]
fn class_mirrors_inherit_identity_equality_without_an_instance_slot() {
    let mut e = Engine::new().unwrap();
    let array = e.intern_class("[Ljava/lang/String;").unwrap();
    let same = e.intern_class("[Ljava/lang/String;").unwrap();
    let other = e.intern_class("[Ljava/lang/Object;").unwrap();
    let int = crate::java::types::resolve(&mut e, "Example", "I").unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let text = e.new_string("java/lang/String").unwrap();
    for (a, b, expected) in [
        (array, same, 1),
        (array, other, 0),
        (int, int, 1),
        (class, text, 0),
        (int, class, 0),
    ] {
        assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(expected));
    }
}

#[test]
fn object_owner_dispatches_string_utf16_and_validates_handles() {
    let mut e = Engine::new().unwrap();
    let object_id = object(&mut e, "java/lang/Object");
    for units in [vec![97, 98, 99], vec![0x4e2d, 0xd800]] {
        let a = e.new_utf16_string(&units).unwrap();
        let b = e.new_utf16_string(&units).unwrap();
        assert_ne!(a, b);
        assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(1));
        let c = e.new_utf16_string(&[97, 98, 100]).unwrap();
        for b in [0, object_id, c] {
            assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(0));
        }
        assert!(run(&mut e, a, u64::MAX).is_err());
    }
}
fn install(e: &mut Engine, name: &str, parent: &str, body: Option<&[u16]>) {
    let mut methods = vec![];
    if let Some(body) = body {
        let mut m = ordinary("(Ljava/lang/Object;)Z", 3, 2, body);
        m.name = "equals".into();
        m.access_flags = 1;
        methods.push(m);
    }
    let mut c = RuntimeClass::new(droidvm_apk::dex::Class {
        name: format!("L{name};"),
        parent: Some(format!("L{parent};")),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods,
    })
    .unwrap();
    c.source = Some(Arc::new(source()));
    e.java_methods.classes.insert(name.into(), c);
}
#[test]
fn custom_equals_runs_even_for_same_receiver_and_null_argument() {
    for (body, result) in [(&[0x1012, 0x000f][..], 1), (&[0x0012, 0x000f][..], 0)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, "Base", "java/lang/Object", Some(body));
        install(&mut e, "Child", "Base", None);
        let a = object(&mut e, "Child");
        let b = object(&mut e, "Child");
        for b in [a, b, 0] {
            assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(result));
        }
        install(&mut e, "Child", "Base", Some(&[0x1012, 0x000f]));
        assert_eq!(run(&mut e, a, a).unwrap(), Returned::Word(1));
    }
}
#[test]
fn unknown_bootstrap_ancestry_and_integer_never_fall_back_to_identity() {
    let mut e = Engine::new().unwrap();
    let a = object(&mut e, "java/lang/Integer");
    let b = object(&mut e, "java/lang/Integer");
    assert!(run(&mut e, a, b).is_err());
    assert!(run(&mut e, a, a).is_err());
    install(&mut e, "Child", "java/lang/Throwable", None);
    let a = object(&mut e, "Child");
    assert!(run(&mut e, a, a).is_err());
}

#[test]
fn equals_null_executes_observable_field_write() {
    let mut e = Engine::new().unwrap();
    install(
        &mut e,
        "test/Class",
        "java/lang/Object",
        Some(&[0x1012, 0x105c, 0, 0x000f]),
    );
    let c = e.java_methods.classes.get_mut("test/Class").unwrap();
    Arc::get_mut(&mut c.definition)
        .unwrap()
        .fields
        .push(droidvm_apk::dex::Field {
            name: "equals".into(),
            descriptor: "Z".into(),
            access_flags: 1,
            is_static: false,
            initial_value: None,
            initial_value_explicit: false,
        });
    let a = object(&mut e, "test/Class");
    assert_eq!(run(&mut e, a, 0).unwrap(), Returned::Word(1));
    let key = ("test/Class".into(), "equals".into(), "Z".into());
    assert!(matches!(
        e.java_instances.values[&a].fields[&key],
        crate::java::values::Value::Boolean(true)
    ));
}

#[test]
fn arrays_use_identity_and_invalid_handles_fail() {
    let mut e = Engine::new().unwrap();
    let a = crate::java::arrays::allocate(&mut e, "Example", "[I", 1).unwrap();
    let b = crate::java::arrays::allocate(&mut e, "Example", "[I", 1).unwrap();
    assert_eq!(run(&mut e, a, a).unwrap(), Returned::Word(1));
    assert_eq!(run(&mut e, a, b).unwrap(), Returned::Word(0));
    assert!(run(&mut e, a, u64::MAX).is_err());
    assert!(run(&mut e, u64::MAX, 0).is_err());
}
#[test]
fn overload_is_not_an_override_and_missing_code_or_native_fails() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "Child", "java/lang/Object", Some(&[0x0012, 0x000f]));
    Arc::get_mut(&mut e.java_methods.classes.get_mut("Child").unwrap().definition)
        .unwrap()
        .methods[0]
        .descriptor = "(Ljava/lang/String;)Z".into();
    let a = object(&mut e, "Child");
    assert_eq!(run(&mut e, a, a).unwrap(), Returned::Word(1));
    for flags in [1, 0x101, 9] {
        install(&mut e, "Child", "java/lang/Object", Some(&[0x1012, 0x000f]));
        let m = &mut Arc::get_mut(&mut e.java_methods.classes.get_mut("Child").unwrap().definition)
            .unwrap()
            .methods[0];
        m.access_flags = flags;
        m.code = None;
        assert!(run(&mut e, a, a).is_err());
    }
}
#[test]
fn throwing_equals_null_propagates_java_exception() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "Child", "java/lang/Object", Some(&[0x0212, 0x0227]));
    let a = object(&mut e, "Child");
    assert!(matches!(
        run(&mut e, a, 0),
        Err(Error::UncaughtJavaException { .. })
    ));
}
#[test]
fn null_receiver_uses_java_exception_and_super_keeps_its_own_path() {
    let mut e = Engine::new().unwrap();
    install(&mut e, "Example", "java/lang/Object", None);
    for (opcode, expected_java) in [(0x206e, true), (0x206f, false)] {
        let mut m = ordinary(
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            2,
            2,
            &[opcode, 0, 0x0010, 0x000a, 0x000f],
        );
        m.code.as_mut().unwrap().outgoing = 2;
        let result = execute_static(
            "Example",
            &m,
            Some(&source()),
            &[Register::Reference(0), Register::Reference(0)],
            Some(&mut e),
        );
        if expected_java {
            assert!(
                matches!(result, Err(Error::UncaughtJavaException { .. })),
                "{result:?}"
            );
        } else {
            assert!(result.is_err());
        }
    }
}

#[test]
fn array_list_equality_is_explicitly_unsupported() {
    let mut e = Engine::new().unwrap();
    let a = object(&mut e, "java/util/ArrayList");
    let b = object(&mut e, "java/util/ArrayList");
    assert!(matches!(
        run(&mut e, a, b),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}
#[test]
fn altered_object_declaration_and_missing_guest_source_are_rejected() {
    let mut e = Engine::new().unwrap();
    let a = object(&mut e, "java/lang/Object");
    Arc::get_mut(
        &mut e
            .java_methods
            .classes
            .get_mut("java/lang/Object")
            .unwrap()
            .definition,
    )
    .unwrap()
    .methods[0]
        .access_flags = 9;
    assert!(run(&mut e, a, a).is_err());
    let mut e = Engine::new().unwrap();
    install(&mut e, "Child", "java/lang/Object", Some(&[0x1012, 0x000f]));
    let a = object(&mut e, "Child");
    e.java_methods.classes.get_mut("Child").unwrap().source = None;
    assert!(run(&mut e, a, a).is_err());
}
#[test]
fn jni_object_equals_uses_dynamic_receiver_and_dex_overrides() {
    use super::super::file_jni_tests::{call, method};
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let class = e.intern_class("java/lang/Object").unwrap();
    let eq = method(&mut e, class, "equals", "(Ljava/lang/Object;)Z");
    let a = e.new_string("same").unwrap();
    let b = e.new_string("same").unwrap();
    assert_ne!(a, b);
    assert_eq!(call(&mut e, 37, &[a, eq, b]), 1);
    assert_eq!(call(&mut e, 67, &[a, class, eq, b]), 0);
    assert_eq!(call(&mut e, 37, &[class, eq, class]), 1);
    assert_eq!(call(&mut e, 37, &[class, eq, 0]), 0);
    install(&mut e, "Base", "java/lang/Object", Some(&[0x1012, 0x000f]));
    install(&mut e, "Child", "Base", None);
    let child = object(&mut e, "Child");
    assert_eq!(call(&mut e, 37, &[child, eq, 0]), 1);
}
