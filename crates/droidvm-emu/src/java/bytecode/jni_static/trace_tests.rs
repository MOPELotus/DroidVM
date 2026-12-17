use super::super::{
    file_jni_tests::{argument, call},
    Register::{self, Reference, Word},
    Returned,
};
use crate::{
    java::{
        bootstrap::trace::{self, OWNER},
        classes::{self, State},
        constructors::throwable,
        values::Value,
    },
    jni, strings, Engine, Error,
};
use droidvm_apk::dex::Method;

fn method(name: &str) -> Method {
    trace::definitions(OWNER).find(|m| m.name == name).unwrap()
}

fn run(e: &mut Engine, name: &str, args: &[Register]) -> Result<Returned, Error> {
    trace::invoke(e, &method(name), args)
}

#[test]
fn jni_lookup_initializes_compatibility_fields_but_queries_use_guest_state() {
    for enabled in [false, true] {
        let mut e = Engine::new().unwrap();
        jni::install_jvm(&mut e).unwrap();
        let class = e.intern_class(OWNER).unwrap();
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        let id = |e: &mut Engine, name: &str| {
            let m = method(name);
            let [n, d] = [m.name, m.descriptor].map(|s| {
                let address = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
                e.write(address, format!("{s}\0").as_bytes()).unwrap();
                address
            });
            let mid = call(e, 113, &[class, n, d]);
            assert_ne!(mid, 0);
            mid
        };
        let query = id(&mut e, "isEnabled");
        let tag = id(&mut e, "isTagEnabled");
        let cls = &e.java_methods.classes[OWNER];
        assert_eq!(cls.state, State::Initialized);
        assert_eq!(
            cls.fields[&("sEnabledTags".into(), "J".into())],
            Value::Long(i64::MIN)
        );
        assert_eq!(
            cls.fields[&("sZygoteDebugFlags".into(), "I".into())],
            Value::Int(0)
        );
        assert_eq!(
            cls.fields[&("TRACE_TAG_APP".into(), "J".into())],
            Value::Long(4096)
        );
        assert!(matches!(
            run(&mut e, "isEnabled", &[]),
            Err(Error::DeviceProfile(_))
        ));
        assert!(matches!(
            run(&mut e, "endSection", &[]),
            Err(Error::DeviceProfile(_))
        ));
        e.configure_app_trace_enabled(enabled).unwrap();
        assert!(e.configure_app_trace_enabled(!enabled).is_err());
        assert_eq!(call(&mut e, 117, &[class, query]), u64::from(enabled));
        for variant in 0..3 {
            let words = argument(&mut e, variant, 4096);
            assert_eq!(
                call(&mut e, 117 + variant, &[class, tag, words]),
                u64::from(enabled)
            );
        }
        assert!(matches!(
            run(&mut e, "isTagEnabled", &[Word(4096), Word(1)]),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn disabled_operations_do_not_validate_section_length_or_emit_events() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, OWNER, 1).unwrap();
    let long = e.new_string(&"x".repeat(128)).unwrap();
    e.configure_app_trace_enabled(false).unwrap();
    for (name, args) in [
        ("beginSection", vec![Reference(long)]),
        ("beginSection", vec![Word(0)]),
        ("endSection", vec![]),
        ("beginAsyncSection", vec![Reference(long), Word(1)]),
        ("endAsyncSection", vec![Reference(long), Word(1)]),
        ("setCounter", vec![Reference(long), Word(0), Word(1)]),
    ] {
        assert!(matches!(run(&mut e, name, &args), Ok(Returned::Void)));
    }
    assert!(matches!(
        run(&mut e, "beginSection", &[Word(1)]),
        Err(Error::InvalidJavaMethod(_))
    ));
    let mut bad = method("beginSection");
    bad.access_flags = 1;
    assert!(matches!(
        trace::invoke(&mut e, &bad, &[Reference(long)]),
        Err(Error::InvalidJavaMethod(_))
    ));
}

#[test]
fn enabled_section_checks_java_length_before_native_recording() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, OWNER, 1).unwrap();
    e.configure_app_trace_enabled(true).unwrap();
    let long = e.new_string(&"🎵".repeat(64)).unwrap();
    let exact = e.new_string(&"x".repeat(127)).unwrap();
    let Err(Error::UncaughtJavaException { object }) =
        run(&mut e, "beginSection", &[Reference(long)])
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalArgumentException"
    );
    let id = throwable::message(&mut e, object).unwrap();
    assert_eq!(
        String::from_utf16(&strings::contents(&e, id).unwrap()).unwrap(),
        "sectionName is too long"
    );
    let Err(Error::UncaughtJavaException { object }) = run(&mut e, "beginSection", &[Reference(0)])
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    for (name, args) in [
        ("beginSection", vec![Reference(exact)]),
        ("endSection", vec![]),
        ("beginAsyncSection", vec![Reference(long), Word(1)]),
        ("endAsyncSection", vec![Reference(long), Word(1)]),
        ("setCounter", vec![Reference(long), Word(0), Word(1)]),
    ] {
        assert!(matches!(
            run(&mut e, name, &args),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}
