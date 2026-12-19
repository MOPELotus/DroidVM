//! Guest JNI lookup and virtual dispatch on live local Binder holders.
use super::super::{
    file_jni_tests::{argument, call, method},
    tests::{bootstrap_method_source, ordinary},
};
use crate::java::{
    application,
    bootstrap::binder::OWNER,
    classes::RuntimeClass,
    instances::{self, Construction},
    method_ids,
    values::Value,
    Key,
};
use crate::{jni, Engine, Error};
use droidvm_apk::dex::Class;
use std::sync::Arc;

const INTERFACE: &str = "android/os/IBinder";
const ATTACH: &str = "(Landroid/os/IInterface;Ljava/lang/String;)V";
const QUERY: &str = "(Ljava/lang/String;)Landroid/os/IInterface;";

fn reject(e: &mut Engine, slot: u32, args: &[u64]) {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    for (i, &arg) in args.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32 + 1), arg).unwrap();
    }
    assert!(jni::guest_call(e, slot).is_err());
    assert_eq!(jni::pending(e), None);
}

#[test]
fn binder_and_interface_share_the_attached_owner_and_descriptor() {
    let (mut e, thread, ..) = application::context_fixture();
    let Value::Reference(owner) = e.java_instances.values[&thread].fields[&(
        "android/app/ActivityThread".into(),
        "mAppThread".into(),
        "Landroid/app/ActivityThread$ApplicationThread;".into(),
    )] else {
        panic!()
    };
    let token = e.new_local_binder(0).unwrap();
    let binder = e.intern_class(OWNER).unwrap();
    let attach = method(&mut e, binder, "attachInterface", ATTACH);
    let name = e.new_string("test.local").unwrap();
    let same = e.new_string("test.local").unwrap();
    let other = e.new_string("other").unwrap();
    call(&mut e, 61, &[token, attach, owner, name]);
    reject(&mut e, 61, &[token, attach, token, other]);
    for class in [binder, e.intern_class(INTERFACE).unwrap()] {
        for which in ["pingBinder", "isBinderAlive"] {
            let ping = method(&mut e, class, which, "()Z");
            assert_eq!(call(&mut e, 37, &[token, ping]), 1);
        }
        let descriptor = method(
            &mut e,
            class,
            "getInterfaceDescriptor",
            "()Ljava/lang/String;",
        );
        let value = call(&mut e, 34, &[token, descriptor]);
        assert_eq!(jni::resolve_reference(&e, value).unwrap(), name);
        let query = method(&mut e, class, "queryLocalInterface", QUERY);
        for variant in 0..3 {
            let arg = argument(&mut e, variant, same);
            let value = call(&mut e, 34 + variant, &[token, query, arg]);
            assert_eq!(jni::resolve_reference(&e, value).unwrap(), owner);
        }
        assert_eq!(call(&mut e, 34, &[token, query, other]), 0);
    }
    call(&mut e, 91, &[token, binder, attach, 0, 0]);
    let descriptor = method(
        &mut e,
        binder,
        "getInterfaceDescriptor",
        "()Ljava/lang/String;",
    );
    assert_eq!(call(&mut e, 34, &[token, descriptor]), 0);
}

// Give the DEX subclass its own live holder so the result of calling Binder
// nonvirtually can be distinguished from the result of its override.
fn subclass(units: &[u16]) -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let mut body = ordinary("()Z", 2, 1, units);
    body.name = "pingBinder".into();
    body.access_flags = 1;
    let mut class = RuntimeClass::new(Class {
        name: "Ltest/Token;".into(),
        parent: Some("Landroid/os/Binder;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![body],
    })
    .unwrap();
    class.source = Some(Arc::new(bootstrap_method_source(
        "Ltest/Token;",
        "pingBinder",
        "Z",
        "Z",
    )));
    e.java_methods.classes.insert("test/Token".into(), class);
    let token = instances::allocate(&mut e, OWNER, "Ltest/Token;").unwrap();
    let handle = e.allocate_local_binder_holder(token).unwrap();
    crate::java::constructors::assign(
        &mut e,
        token,
        OWNER,
        "mObject",
        "J",
        Value::Long(handle as i64),
    )
    .unwrap();
    e.java_instances
        .values
        .get_mut(&token)
        .unwrap()
        .construction = Construction::Complete;
    (e, token, handle)
}

#[test]
fn binder_virtual_calls_run_the_dex_override_and_nonvirtual_calls_require_the_holder() {
    let (mut e, token, handle) = subclass(&[0x0012, 0x000f]);
    let binder = e.intern_class(OWNER).unwrap();
    let iface = e.intern_class(INTERFACE).unwrap();
    let ping = method(&mut e, binder, "pingBinder", "()Z");
    let abstract_ping = method(&mut e, iface, "pingBinder", "()Z");
    for id in [ping, abstract_ping] {
        assert_eq!(call(&mut e, 37, &[token, id]), 0);
        assert_eq!(jni::pending(&e), None);
    }
    assert_eq!(call(&mut e, 67, &[token, binder, ping]), 1);
    reject(&mut e, 67, &[token, iface, ping]);
    reject(&mut e, 67, &[token, iface, abstract_ping]);
    let unrelated = e.new_string("x").unwrap();
    reject(&mut e, 37, &[unrelated, ping]);
    reject(&mut e, 37, &[0, ping]);
    e.release_local_binder_holder(token, handle).unwrap();
    reject(&mut e, 67, &[token, binder, ping]);
}

#[test]
fn binder_lookup_rejects_unavailable_declarations() {
    let mut e = Engine::new().unwrap();
    for (class, name, descriptor, is_static) in [
        (INTERFACE, "attachInterface", ATTACH, false),
        (OWNER, "pingBinder", "()Z", true),
        (INTERFACE, "pingBinder", "()I", false),
    ] {
        let key = Key {
            class: class.into(),
            name: name.into(),
            descriptor: descriptor.into(),
            is_static,
        };
        assert!(!method_ids::discover(&mut e, &key).unwrap());
        assert!(!e.java_methods.ids.contains_key(&key));
    }
    let methods = &mut Arc::make_mut(
        &mut e
            .java_methods
            .classes
            .get_mut(INTERFACE)
            .unwrap()
            .definition,
    )
    .methods;
    methods
        .iter_mut()
        .find(|m| m.name == "pingBinder")
        .unwrap()
        .access_flags = 1;
    let key = Key {
        class: INTERFACE.into(),
        name: "pingBinder".into(),
        descriptor: "()Z".into(),
        is_static: false,
    };
    assert!(matches!(
        method_ids::discover(&mut e, &key),
        Err(Error::InvalidJavaMethod(_))
    ));
    assert!(!e.java_methods.ids.contains_key(&key));
}

#[test]
fn binder_interface_call_publishes_an_exception_from_the_override() {
    let (mut e, token, _) = subclass(&[0x0012, 0x0027]);
    let iface = e.intern_class(INTERFACE).unwrap();
    let ping = method(&mut e, iface, "pingBinder", "()Z");
    assert_eq!(call(&mut e, 37, &[token, ping]), 0);
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&thrown].class,
        "java/lang/NullPointerException"
    );
}
