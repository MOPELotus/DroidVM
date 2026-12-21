use super::{class_not_found, no_class_def_found, no_such_field, no_such_method};
use crate::java::{arrays, assignability, classes::State, instances::Construction, values::Value};
use crate::{jni, strings, Engine, Error};

fn field(e: &Engine, object: u64, name: &str, descriptor: &str) -> u64 {
    let key = ("java/lang/Throwable".into(), name.into(), descriptor.into());
    let Value::Reference(id) = e.java_instances.values[&object].fields[&key] else {
        panic!("expected reference for Throwable.{name}");
    };
    id
}

#[test]
fn no_such_method_completes_the_entire_error_hierarchy_without_raising() {
    let mut e = Engine::new().unwrap();
    let object = no_such_method(&mut e, "missing").unwrap();
    let chain = [
        "java/lang/Object",
        "java/lang/Throwable",
        "java/lang/Error",
        "java/lang/LinkageError",
        "java/lang/IncompatibleClassChangeError",
        "java/lang/NoSuchMethodError",
    ];
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, "java/lang/NoSuchMethodError");
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(
        instance.constructed_owners,
        std::collections::HashSet::from(chain.map(String::from))
    );
    for owner in chain {
        assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        assert!(assignability::reference(&mut e, object, &format!("L{owner};")).unwrap());
    }
    assert!(crate::java::is_throwable(&mut e, object).unwrap());
    assert!(!assignability::reference(&mut e, object, "Ljava/lang/String;").unwrap());
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn throwable_shares_empty_sentinels_but_owns_its_message_and_native_trace() {
    let mut e = Engine::new().unwrap();
    let message = "missing\0方法🦀";
    let units: Vec<_> = message.encode_utf16().collect();
    let literal = e.intern_utf16_string(&units).unwrap();
    let first = no_such_method(&mut e, message).unwrap();
    let second = no_such_method(&mut e, message).unwrap();
    assert_ne!(first, second);

    let stack_type = "[Ljava/lang/StackTraceElement;";
    let stack = field(&e, first, "stackTrace", stack_type);
    let suppressed = field(&e, first, "suppressedExceptions", "Ljava/util/List;");
    let classes = &e.java_methods.classes;
    assert_eq!(
        classes["libcore/util/EmptyArray"].fields
            [&("STACK_TRACE_ELEMENT".into(), stack_type.into())],
        Value::Reference(stack)
    );
    assert_eq!(arrays::descriptor(&e, stack), Some(stack_type));
    assert_eq!(arrays::length(&e, stack).unwrap(), 0);
    assert_eq!(
        classes["java/util/Collections"].fields[&("EMPTY_LIST".into(), "Ljava/util/List;".into())],
        Value::Reference(suppressed)
    );
    assert_eq!(
        e.java_instances.values[&suppressed].class,
        "java/util/Collections$EmptyList"
    );
    assert_eq!(
        classes["java/lang/Throwable"].fields[&(
            "EMPTY_THROWABLE_ARRAY".into(),
            "[Ljava/lang/Throwable;".into()
        )],
        Value::Reference(0)
    );

    let [a, b] = [first, second].map(|object| {
        assert_eq!(field(&e, object, "cause", "Ljava/lang/Throwable;"), object);
        assert_eq!(field(&e, object, "stackTrace", stack_type), stack);
        assert_eq!(
            field(&e, object, "suppressedExceptions", "Ljava/util/List;"),
            suppressed
        );
        let text = field(&e, object, "detailMessage", "Ljava/lang/String;");
        assert_ne!(text, literal);
        assert_eq!(
            strings::contents(&e, text).unwrap().as_ref(),
            units.as_slice()
        );

        // ART's depth-zero AArch64 trace still has a slot for the method/PC array.
        let trace = field(&e, object, "backtrace", "Ljava/lang/Object;");
        assert_eq!(arrays::descriptor(&e, trace), Some("[Ljava/lang/Object;"));
        assert_eq!(arrays::length(&e, trace).unwrap(), 1);
        let pointers = arrays::get_reference(&e, trace, 0).unwrap();
        assert_eq!(arrays::descriptor(&e, pointers), Some("[J"));
        assert_eq!(arrays::length(&e, pointers).unwrap(), 0);
        (text, trace, pointers)
    });
    assert_ne!(a.0, b.0);
    assert_ne!(a.1, b.1);
    assert_ne!(a.2, b.2);
}

#[test]
fn pending_exception_prevents_allocation_and_is_preserved() {
    let mut e = Engine::new().unwrap();
    let original = no_such_method(&mut e, "original").unwrap();
    jni::raise(&mut e, original).unwrap();
    let next = e.objects.next;
    assert!(matches!(
        no_such_method(&mut e, "second"),
        Err(Error::JniContext(_))
    ));
    assert_eq!(e.objects.next, next);
    assert_eq!(jni::pending(&e), Some(original));
}

#[test]
fn managed_frames_cannot_silently_become_an_empty_trace() {
    let mut e = Engine::new().unwrap();
    let next = e.objects.next;
    for (execution, initialization) in [(1, 0), (0, 1)] {
        e.java_methods.execution_depth = execution;
        e.java_methods.initialization_depth = initialization;
        assert!(matches!(
            no_such_method(&mut e, "missing"),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(e.objects.next, next);
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn missing_constructor_is_checked_and_keeps_the_uninitialized_cause_sentinel() {
    let mut e = Engine::new().unwrap();
    let object = super::missing_constructor(&mut e, "pkg.Widget.<init> []").unwrap();
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, "java/lang/NoSuchMethodException");
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(instance.constructed_owners.len(), 5);
    assert!(instance
        .constructed_owners
        .contains("java/lang/ReflectiveOperationException"));
    assert_eq!(field(&e, object, "cause", "Ljava/lang/Throwable;"), object);
    assert!(
        assignability::reference(&mut e, object, "Ljava/lang/ReflectiveOperationException;")
            .unwrap()
    );
    assert!(!assignability::reference(&mut e, object, "Ljava/lang/Error;").unwrap());
    assert_eq!(
        e.java_methods.classes[super::METHOD_EXCEPTION].fields
            [&("serialVersionUID".into(), "J".into())],
        Value::Long(5_034_388_446_362_600_923)
    );
    assert_eq!(jni::pending(&e), None);
    jni::raise(&mut e, object).unwrap();
    jni::call(&mut e, 16).unwrap();
    assert_eq!(jni::pending(&e), Some(object));
    assert_eq!(
        crate::stdio::captured_stderr(&e),
        b"java.lang.NoSuchMethodException: pkg.Widget.<init> []\n"
    );
}

#[test]
fn class_not_found_constructs_the_checked_exception_with_an_explicit_null_cause() {
    let mut e = Engine::new().unwrap();
    let object = class_not_found(&mut e, "pkg.缺少").unwrap();
    let chain = [
        "java/lang/Object",
        "java/lang/Throwable",
        "java/lang/Exception",
        "java/lang/ReflectiveOperationException",
        "java/lang/ClassNotFoundException",
    ];
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, "java/lang/ClassNotFoundException");
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(
        instance.constructed_owners,
        std::collections::HashSet::from(chain.map(String::from))
    );
    for owner in chain {
        assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
    }
    assert_eq!(field(&e, object, "cause", "Ljava/lang/Throwable;"), 0);
    assert_eq!(jni::pending(&e), None);
    let error = no_such_field(&mut e, "missing").unwrap();
    assert_eq!(field(&e, error, "cause", "Ljava/lang/Throwable;"), error);

    jni::raise(&mut e, object).unwrap();
    jni::call(&mut e, 16).unwrap();
    assert_eq!(jni::pending(&e), Some(object));
    assert_eq!(
        crate::stdio::captured_stderr(&e),
        "java.lang.ClassNotFoundException: pkg.缺少\n".as_bytes()
    );
    assert_eq!(field(&e, object, "backtrace", "Ljava/lang/Object;"), 0);
}

#[test]
fn failed_resolution_preserves_the_cause_and_constructs_only_the_linkage_error_chain() {
    let mut e = Engine::new().unwrap();
    let cause = class_not_found(&mut e, "pkg.Missing").unwrap();
    let message = "Failed resolution of: Lpkg/Missing;";
    let error = no_class_def_found(&mut e, message, cause).unwrap();
    let chain = [
        "java/lang/Object",
        "java/lang/Throwable",
        "java/lang/Error",
        "java/lang/LinkageError",
        "java/lang/NoClassDefFoundError",
    ];
    let instance = &e.java_instances.values[&error];
    assert_eq!(instance.class, "java/lang/NoClassDefFoundError");
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(
        instance.constructed_owners,
        std::collections::HashSet::from(chain.map(String::from))
    );
    for owner in chain {
        assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
    }
    let leaf = &e.java_methods.classes["java/lang/NoClassDefFoundError"];
    assert_eq!(leaf.definition.fields.len(), 1);
    assert_eq!(leaf.definition.fields[0].access_flags, 26);
    assert_eq!(
        leaf.fields[&("serialVersionUID".into(), "J".into())],
        Value::Long(9_095_859_863_287_012_458)
    );
    assert_eq!(
        e.java_methods.classes["java/lang/IncompatibleClassChangeError"].state,
        State::Uninitialized
    );
    assert_eq!(field(&e, error, "cause", "Ljava/lang/Throwable;"), cause);
    assert_eq!(field(&e, cause, "cause", "Ljava/lang/Throwable;"), 0);
    for (object, expected) in [(error, message), (cause, "pkg.Missing")] {
        let text = field(&e, object, "detailMessage", "Ljava/lang/String;");
        assert_eq!(
            String::from_utf16(&strings::contents(&e, text).unwrap()).unwrap(),
            expected
        );
    }
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn failed_resolution_requires_a_cleared_constructed_class_not_found_exception() {
    let mut e = Engine::new().unwrap();
    let cause = class_not_found(&mut e, "pkg.Missing").unwrap();
    let other = no_such_field(&mut e, "field").unwrap();
    let next = e.objects.next;
    for invalid in [0, other, u64::MAX] {
        assert!(no_class_def_found(&mut e, "missing", invalid).is_err());
        assert_eq!(e.objects.next, next);
    }
    jni::raise(&mut e, cause).unwrap();
    assert!(matches!(
        no_class_def_found(&mut e, "missing", cause),
        Err(Error::JniContext(_))
    ));
    assert_eq!(jni::pending(&e), Some(cause));
    assert_eq!(e.objects.next, next);
    jni::call(&mut e, 17).unwrap();
    let error = no_class_def_found(&mut e, "missing", cause).unwrap();
    assert_eq!(field(&e, error, "cause", "Ljava/lang/Throwable;"), cause);
}

#[test]
fn ordinary_class_definition_error_constructors_keep_the_self_sentinel() {
    let mut e = Engine::new().unwrap();
    let mirror = e.intern_class("java/lang/NoClassDefFoundError").unwrap();
    let text = e.alloc_data(2, 1).unwrap();
    e.write(text, b"x\0").unwrap();
    for message in [0, text] {
        assert_eq!(invoke(&mut e, 14, mirror, message).unwrap(), 0);
        let object = jni::pending(&e).unwrap();
        assert_eq!(field(&e, object, "cause", "Ljava/lang/Throwable;"), object);
        jni::call(&mut e, 17).unwrap();
    }
}

#[test]
fn class_not_found_rejects_a_skipped_exception_superclass_before_allocation() {
    let mut e = Engine::new().unwrap();
    let parent = e
        .java_methods
        .classes
        .get_mut("java/lang/ReflectiveOperationException")
        .unwrap();
    std::sync::Arc::get_mut(&mut parent.definition)
        .unwrap()
        .parent = Some("Ljava/lang/Throwable;".into());
    let next = e.objects.next;
    assert!(matches!(
        class_not_found(&mut e, "pkg.Missing"),
        Err(Error::InvalidJavaObject(_))
    ));
    assert_eq!(e.objects.next, next);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn aggregate_onload_diagnostic_preserves_the_cause_and_redacts_guest_text() {
    let mut e = Engine::new().unwrap();
    let object = no_such_method(&mut e, "private test message").unwrap();
    jni::raise(&mut e, object).unwrap();
    let error = e.onload_context("test.so", Error::UncaughtJavaException { object });
    assert_eq!(
        error.to_string(),
        "test.so JNI_OnLoad left java/lang/NoSuchMethodError pending"
    );
    assert!(!format!("{error:?}").contains("private test message"));
    assert!(matches!(error, Error::LibraryOnLoadException { source, .. }
        if matches!(*source, Error::UncaughtJavaException { object: id } if id == object)));
    assert_eq!(jni::pending(&e), Some(object));
    assert!(matches!(
        e.onload_context("test.so", Error::Timeout(7)),
        Error::Timeout(7)
    ));
    assert!(matches!(
        e.onload_context("test.so", Error::UncaughtJavaException { object: 0 }),
        Error::UncaughtJavaException { object: 0 }
    ));
}

fn invoke(e: &mut Engine, slot: u32, first: u64, second: u64) -> Result<u64, Error> {
    use crate::RegisterARM64;
    e.uc.reg_write(RegisterARM64::X1, first)?;
    e.uc.reg_write(RegisterARM64::X2, second)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn unary(e: &mut Engine, slot: u32, arg: u64) -> u64 {
    invoke(e, slot, arg, 0).unwrap()
}

#[test]
fn throw_new_distinguishes_null_empty_and_modified_utf_messages() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/NoSuchFieldError").unwrap();
    let ptr = e.alloc_data(10, 1).unwrap();
    e.write(ptr, b"A\xc0\x80\xf0\x9f\xa6\x80\0").unwrap();
    let before = e.java_methods.ids.len();
    let mut log = String::new();
    for (message, suffix) in [(0, ""), (ptr + 7, ": "), (ptr, ": A\0🦀")] {
        unary(&mut e, 19, 4);
        let local = unary(&mut e, 25, class);
        e.set_ret(0x1234).unwrap();
        assert_eq!(invoke(&mut e, 14, local, message).unwrap(), 0);
        let original = jni::pending(&e).unwrap();
        let thrown = unary(&mut e, 15, 0);
        assert_eq!(unary(&mut e, 232, thrown), 1);
        assert_eq!(jni::resolve_reference(&e, thrown).unwrap(), original);
        unary(&mut e, 20, 0);
        assert!(jni::resolve_reference(&e, thrown).is_err());
        assert!(invoke(&mut e, 14, class, 0).is_err());
        assert_eq!(jni::pending(&e), Some(original));
        unary(&mut e, 16, 0);
        log.push_str("java.lang.NoSuchFieldError");
        log.push_str(suffix);
        log.push('\n');
        assert_eq!(crate::stdio::captured_stderr(&e), log.as_bytes());
        unary(&mut e, 17, 0);
        assert_eq!(jni::pending(&e), None);
    }
    assert_eq!(e.java_methods.ids.len(), before + 2);
}

#[test]
fn throw_new_rejects_unverified_classes_and_unreadable_messages() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/ClassNotFoundException").unwrap();
    let other = e.intern_class("java/lang/String").unwrap();
    let value = e.new_string("not a class").unwrap();
    let before = e.java_methods.ids.len();
    for (mirror, pointer) in [(0, 0), (other, 0), (value, 0), (class, u64::MAX)] {
        assert!(invoke(&mut e, 14, mirror, pointer).is_err());
        assert_eq!(jni::pending(&e), None);
        assert_eq!(e.java_methods.ids.len(), before);
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn illegal_state_initializes_the_allocated_receiver_and_preserves_message_identity() {
    let mut e = Engine::new().unwrap();
    let message = e.new_string("unavailable").unwrap();
    for text in [message, 0] {
        let object = crate::java::instances::allocate(
            &mut e,
            super::ILLEGAL_STATE,
            "Ljava/lang/IllegalStateException;",
        )
        .unwrap();
        assert!(super::initialize_exception(&mut e, super::ILLEGAL_STATE, object, object).is_err());
        super::initialize_exception(&mut e, super::ILLEGAL_STATE, object, text).unwrap();
        assert_eq!(
            field(&e, object, "detailMessage", "Ljava/lang/String;"),
            text
        );
        assert_eq!(field(&e, object, "cause", "Ljava/lang/Throwable;"), object);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Complete
        );
        assert!(super::initialize_exception(&mut e, super::ILLEGAL_STATE, object, text).is_err());
    }
}

#[test]
fn receiver_registration_location_is_an_unraised_android_exception_with_a_trace() {
    let mut e = Engine::new().unwrap();
    let id = super::construct_native(&mut e, super::RECEIVER_LEAK, super::Message::Reference(0))
        .unwrap();
    assert_eq!(jni::pending(&e), None);
    assert_eq!(field(&e, id, "detailMessage", "Ljava/lang/String;"), 0);
    assert_eq!(field(&e, id, "cause", "Ljava/lang/Throwable;"), id);
    assert_ne!(field(&e, id, "backtrace", "Ljava/lang/Object;"), 0);
    let obj = &e.java_instances.values[&id];
    assert_eq!(obj.construction, Construction::Complete);
    assert!(obj
        .constructed_owners
        .contains("android/util/AndroidRuntimeException"));
    assert!(obj.constructed_owners.contains(super::RECEIVER_LEAK));
}

#[test]
fn sqlite_open_errors_keep_their_exact_type_message_and_sql_exception_ancestry() {
    use super::{from_reference, SQL, SQLITE, SQLITE_CANT_OPEN};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let text = e.new_string("cannot open file").unwrap();
    for (leaf, ancestors) in [
        (SQL, &[SQL][..]),
        (SQLITE, &[SQL, SQLITE][..]),
        (SQLITE_CANT_OPEN, &[SQL, SQLITE, SQLITE_CANT_OPEN][..]),
    ] {
        for message in [0, text] {
            let id = from_reference(&mut e, leaf, message).unwrap();
            assert_eq!(super::message(&mut e, id).unwrap(), message);
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.class, leaf);
            assert_eq!(obj.construction, Construction::Complete);
            assert_eq!(
                field(&e, id, "detailMessage", "Ljava/lang/String;"),
                message
            );
            assert_eq!(field(&e, id, "cause", "Ljava/lang/Throwable;"), id);
            assert_ne!(field(&e, id, "backtrace", "Ljava/lang/Object;"), 0);
            for &class in ancestors {
                assert!(e.java_instances.values[&id]
                    .constructed_owners
                    .contains(class));
                assert!(assignability::reference(&mut e, id, &format!("L{class};")).unwrap());
            }
            assert!(assignability::reference(&mut e, id, "Ljava/lang/RuntimeException;").unwrap());
            assert!(!assignability::reference(&mut e, id, "Ljava/io/IOException;").unwrap());
            assert_eq!(
                assignability::reference(&mut e, id, &format!("L{SQLITE_CANT_OPEN};")).unwrap(),
                leaf == SQLITE_CANT_OPEN
            );
        }
    }
}

#[test]
fn service_throwables_only_declare_their_actual_message_constructors() {
    let e = crate::Engine::new().unwrap();
    for class in [
        super::SECURITY,
        super::SERVICE_TRACE,
        super::FOREGROUND_DENIED,
        super::BACKGROUND_DENIED,
    ] {
        let mut key = crate::java::Key {
            class: class.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
            is_static: false,
        };
        assert_eq!(super::declared(&e, &key).unwrap(), class == super::SECURITY);
        key.descriptor = "(Ljava/lang/String;)V".into();
        assert!(super::declared(&e, &key).unwrap());
    }
}
