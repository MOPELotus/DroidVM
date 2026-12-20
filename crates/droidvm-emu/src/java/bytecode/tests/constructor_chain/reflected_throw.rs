//! Exercise public reflection through JNI and a DEX body that throws null.
use super::*;
use crate::java::bytecode::file_jni_tests::{call, method as lookup};
use crate::java::values::Value;

const WRAPPER: &str = "java/lang/reflect/InvocationTargetException";
const THROWABLE: &str = "java/lang/Throwable";

fn throwing(constructor: bool) -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install(&mut e, PARENT, 1);
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let mut m = ordinary("()V", 2, u16::from(constructor), &[0x0012, 0x0027]);
    m.name = if constructor { "<init>" } else { "explode" }.into();
    m.access_flags = if constructor { 0x10001 } else { 9 };
    class.source = Some(Arc::new(bootstrap_method_source(
        "Ltest/Child;",
        &m.name,
        "V",
        "V",
    )));
    Arc::make_mut(&mut class.definition).methods = vec![m];
    let class = e.intern_class("java/lang/Class").unwrap();
    let child = e.intern_class(CHILD).unwrap();
    let (member, method) = if constructor {
        let id = lookup(
            &mut e,
            class,
            "getDeclaredConstructor",
            "([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
        );
        let handle = call(&mut e, 34, &[child, id, 0]);
        let ctor = e.intern_class("java/lang/reflect/Constructor").unwrap();
        (
            handle,
            lookup(
                &mut e,
                ctor,
                "newInstance",
                "([Ljava/lang/Object;)Ljava/lang/Object;",
            ),
        )
    } else {
        let id = lookup(
            &mut e,
            class,
            "getMethod",
            "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
        );
        let name = e.new_string("explode").unwrap();
        let handle = call(&mut e, 34, &[child, id, name, 0]);
        let method = e.intern_class("java/lang/reflect/Method").unwrap();
        (
            handle,
            lookup(
                &mut e,
                method,
                "invoke",
                "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            ),
        )
    };
    (e, member, method)
}

fn check(e: &mut Engine) {
    let wrapper = jni::pending(e).unwrap();
    call(e, 17, &[]);
    let instance = &e.java_instances.values[&wrapper];
    assert_eq!(instance.class, WRAPPER);
    let field = |owner: &str, name: &str, ty: &str| {
        instance.fields[&(owner.into(), name.into(), ty.into())].clone()
    };
    assert_eq!(
        field(THROWABLE, "detailMessage", "Ljava/lang/String;"),
        Value::Reference(0)
    );
    assert_eq!(
        field(THROWABLE, "cause", "Ljava/lang/Throwable;"),
        Value::Reference(0)
    );
    let Value::Reference(target) = field(WRAPPER, "target", "Ljava/lang/Throwable;") else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&target].class,
        "java/lang/NullPointerException"
    );
    for (owner, name) in [
        (WRAPPER, "getTargetException"),
        (WRAPPER, "getCause"),
        (THROWABLE, "getCause"),
    ] {
        let class = e.intern_class(owner).unwrap();
        let method = lookup(e, class, name, "()Ljava/lang/Throwable;");
        let handle = call(e, 34, &[wrapper, method]);
        assert_eq!(jni::resolve_reference(e, handle).unwrap(), target);
        if owner == THROWABLE {
            assert_eq!(call(e, 64, &[wrapper, class, method]), 0);
            let leaf = e.intern_class("java/lang/NullPointerException").unwrap();
            assert_eq!(
                lookup(e, leaf, "getCause", "()Ljava/lang/Throwable;"),
                method
            );
            assert_eq!(call(e, 34, &[target, method]), 0);
        }
    }
    let source = bootstrap_method_source(
        "Ljava/lang/Throwable;",
        "getCause",
        "Ljava/lang/Throwable;",
        "L",
    );
    let mut get = ordinary(
        "(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
        1,
        1,
        &[0x106e, 0, 0, 0x000c, 0x0011],
    );
    get.code.as_mut().unwrap().outgoing = 1;
    assert_eq!(
        execute_static(
            "Example",
            &get,
            Some(&source),
            &[Register::Reference(wrapper)],
            Some(e)
        )
        .unwrap(),
        Returned::Reference(target)
    );
    assert!(
        crate::java::constructors::throwable::render(e, wrapper, String::new())
            .unwrap()
            .contains("Caused by: java.lang.NullPointerException")
    );
}

#[test]
fn reflected_method_wraps_the_original_throwable() {
    let (mut e, member, invoke) = throwing(false);
    assert_eq!(call(&mut e, 34, &[member, invoke, 0, 0]), 0);
    check(&mut e);
}

#[test]
fn reflected_constructor_wraps_the_original_throwable() {
    let (mut e, member, invoke) = throwing(true);
    assert_eq!(call(&mut e, 34, &[member, invoke, 0]), 0);
    check(&mut e);
}

#[test]
fn reflective_initialization_failure_is_not_a_target_exception() {
    for constructor in [false, true] {
        let (mut e, member, invoke) = throwing(constructor);
        let class = e.java_methods.classes.get_mut(CHILD).unwrap();
        Arc::make_mut(&mut class.definition)
            .methods
            .push(method(1, &[0x0012, 0x0027]));
        let args = [member, invoke, 0, 0];
        let end = if constructor { 3 } else { 4 };
        assert_eq!(call(&mut e, 34, &args[..end]), 0);
        let error = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&error].class,
            "java/lang/ExceptionInInitializerError"
        );
        assert!(!e.java_instances.values.values().any(|v| v.class == WRAPPER));
    }
}

#[test]
fn invocation_target_has_no_string_only_constructor() {
    let mut e = Engine::new().unwrap();
    let key = Key {
        class: WRAPPER.into(),
        name: "<init>".into(),
        descriptor: "(Ljava/lang/String;)V".into(),
        is_static: false,
    };
    assert!(!method_ids::discover(&mut e, &key).unwrap());
    assert!(!e.java_methods.ids.contains_key(&key));
}

#[test]
fn jni_declared_members_have_fresh_typed_arrays_and_independent_access() {
    use crate::java::{arrays, class_queries::reflection};
    let (mut e, _, _) = throwing(true);
    let class = e.intern_class("java/lang/Class").unwrap();
    let child = e.intern_class(CHILD).unwrap();
    let id = lookup(
        &mut e,
        class,
        "getConstructor",
        "([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
    );
    let handle = call(&mut e, 34, &[child, id, 0]);
    let public = jni::resolve_reference(&e, handle).unwrap();
    reflection::set_access(&mut e, public, true).unwrap();
    for (query, component, count) in [
        ("getConstructors", "[Ljava/lang/reflect/Constructor;", 1),
        (
            "getDeclaredConstructors",
            "[Ljava/lang/reflect/Constructor;",
            1,
        ),
        ("getDeclaredFields", "[Ljava/lang/reflect/Field;", 0),
    ] {
        let method = lookup(&mut e, class, query, &format!("(){component}"));
        let mut fetch = || {
            let handle = call(&mut e, 34, &[child, method]);
            jni::resolve_reference(&e, handle).unwrap()
        };
        let a = fetch();
        let b = fetch();
        assert_ne!(a, b);
        assert_eq!(arrays::descriptor(&e, a), Some(component));
        assert_eq!(arrays::length(&e, a).unwrap(), count);
        if count == 1 {
            let first = arrays::get_reference(&e, a, 0).unwrap();
            let second = arrays::get_reference(&e, b, 0).unwrap();
            reflection::set_access(&mut e, first, true).unwrap();
            assert!(!reflection::access(&e, second).unwrap());
        }
    }
}
