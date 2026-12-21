//! Bootstrap declarations must remain inert until Method.invoke.
use super::*;
use crate::java::{bootstrap, boxed, classes::State};

const THREAD: &str = "android/app/ActivityThread";

fn engine() -> Engine {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e
}

#[test]
fn process_lookup_is_inert_and_invocation_requires_configured_startup() {
    let mut e = engine();
    let class = e.intern_class(THREAD).unwrap();
    let name = e.new_string("currentProcessName").unwrap();
    let method = declared_method(&mut e, class, name, 0).unwrap();
    let public = public_method(&mut e, class, name, 0).unwrap();
    assert_ne!(method, public);
    let fields = &e.java_instances.values[&method].fields;
    assert!(!fields.contains_key(&(EXEC.into(), "dexMethodIndex".into(), "I".into())));
    assert_eq!(target(&e, method).unwrap().0, target(&e, public).unwrap().0);
    assert!(!access(&e, method).unwrap());
    set_access(&mut e, method, true).unwrap();
    assert!(access(&e, method).unwrap());
    assert!(!access(&e, public).unwrap());
    assert_eq!(e.java_methods.classes[THREAD].state, State::Uninitialized);
    assert!(matches!(
        invoke(&mut e, method, 0, 0),
        Err(Error::JavaClassInitializationUnavailable(_))
    ));
}

#[test]
fn static_process_lookup_ignores_receiver_and_rejects_wrong_signatures() {
    let mut e = engine();
    e.configure_debug_store_enabled(false).unwrap();
    e.configure_hardware_timeout(None).unwrap();
    let class = e.intern_class(THREAD).unwrap();
    let name = e.new_string("currentProcessName").unwrap();
    let params = arrays::allocate(&mut e, THREAD, "[Ljava/lang/Class;", 1).unwrap();
    arrays::put_reference(&mut e, params, 0, class).unwrap();
    let absent = e.new_string("missing").unwrap();
    for result in [
        declared_method(&mut e, class, name, params),
        public_method(&mut e, class, absent, 0),
    ] {
        let Err(Error::UncaughtJavaException { object }) = result else {
            panic!("{result:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NoSuchMethodException"
        );
    }
    let method = public_method(&mut e, class, name, 0).unwrap();
    assert!(instantiate(&mut e, method, 0).is_err());
    assert!(declared_constructor(&mut e, class, 0).is_err());
    assert_eq!(invoke(&mut e, method, name, 0).unwrap(), 0);
    assert_eq!(e.java_methods.classes[THREAD].state, State::Initialized);
    assert!(invoke(&mut e, method, 0, params).is_err());
}

#[test]
fn static_boolean_result_and_wide_parameter_preserve_their_types() {
    let mut e = engine();
    let params = arrays::allocate(&mut e, THREAD, "[Ljava/lang/Class;", 1).unwrap();
    let args = arrays::allocate(&mut e, THREAD, "[Ljava/lang/Object;", 1).unwrap();
    let text = e.intern_class("android/text/TextUtils").unwrap();
    let sequence = e.intern_class("java/lang/CharSequence").unwrap();
    arrays::put_reference(&mut e, params, 0, sequence).unwrap();
    let name = e.new_string("isEmpty").unwrap();
    let method = declared_method(&mut e, text, name, params).unwrap();
    let result = invoke(&mut e, method, 0, args).unwrap();
    assert_eq!(result, bootstrap::boolean::value_of(&mut e, true).unwrap());
    let long = e.intern_class(boxed::LONG).unwrap();
    let primitive = types::resolve(&mut e, THREAD, "J").unwrap();
    arrays::put_reference(&mut e, params, 0, primitive).unwrap();
    let name = e.new_string("valueOf").unwrap();
    let method = declared_method(&mut e, long, name, params).unwrap();
    classes::initialize_engine(&mut e, boxed::LONG, 1).unwrap();
    let bits = 0x1234_5678_9abc_def0;
    let number = boxed::new_long(&mut e, bits).unwrap();
    arrays::put_reference(&mut e, args, 0, number).unwrap();
    let result = invoke(&mut e, method, 0, args).unwrap();
    assert_eq!(boxed::long_value(&mut e, result).unwrap(), bits as u64);
}

#[test]
fn object_lookup_validates_the_pinned_root_and_preserves_missing_member_exceptions() {
    let mut e = engine();
    let root = e.intern_class(OBJECT).unwrap();
    let name = e.new_string("hashCode").unwrap();
    let method = declared_method(&mut e, root, name, 0).unwrap();
    let (key, _) = target(&e, method).unwrap();
    assert_eq!(key.class, OBJECT);
    assert_eq!(key.descriptor, "()I");
    assert!(!e.java_instances.values[&method].fields.contains_key(&(
        EXEC.into(),
        "dexMethodIndex".into(),
        "I".into()
    )));
    for missing in ["absent", "internalClone"] {
        let name = e.new_string(missing).unwrap();
        let err = declared_method(&mut e, root, name, 0).unwrap_err();
        assert_eq!(
            e.java_instances.values[&err.uncaught_java_object().unwrap()].class,
            "java/lang/NoSuchMethodException"
        );
    }
    let class = e.java_methods.classes.get_mut(OBJECT).unwrap();
    std::sync::Arc::make_mut(&mut class.definition)
        .methods
        .clear();
    assert!(matches!(
        declared_method(&mut e, root, name, 0),
        Err(Error::InvalidJavaMethod(_))
    ));
    assert!(target(&e, method).is_err());
}
