use super::*;
use crate::java::{
    application, bootstrap::new_default, bytecode::native_virtual::explicit_intent, instances,
    native_methods::START_FOREGROUND,
};

fn call(e: &mut Engine, id: u64, arg: Register) -> Result<Returned, Error> {
    let target = MemberReference {
        owner: "Landroid/content/Context;".into(),
        name: "startForegroundService".into(),
        descriptor: START_FOREGROUND.into(),
    };
    assert!(super::super::is_query(&target));
    super::super::jni_query(e, &target, id, &[arg])
}

fn exception(e: &mut Engine, ctx: u64, arg: Register, class: &str, text: &str) {
    let Err(Error::UncaughtJavaException { object }) = call(e, ctx, arg) else {
        panic!("expected a Java exception")
    };
    assert_eq!(e.java_instances.values[&object].class, class);
    let message = throwable::message(e, object).unwrap();
    assert_eq!(
        crate::strings::contents(e, message).unwrap().as_ref(),
        text.encode_utf16().collect::<Vec<_>>()
    );
}

#[test]
fn wrapper_rejects_implicit_service_before_preparing_the_intent() {
    let (mut e, _, pkg, _, _, ctx) = application::context_fixture();
    let app = new_default(&mut e, INTENT, "Landroid/app/Application;").unwrap();
    e.attach_application_context(app, ctx).unwrap();
    for arg in [Register::Word(0), Register::Reference(0)] {
        exception(&mut e,app,arg,"java/lang/NullPointerException","Attempt to invoke virtual method 'android.content.ComponentName android.content.Intent.getComponent()' on a null object reference");
    }
    let info = read_ref(&mut e, pkg, PKG, "mApplicationInfo", INFO).unwrap();
    let set_sdk = |e: &mut Engine, sdk| {
        assign(
            e,
            info,
            "android/content/pm/ApplicationInfo",
            "targetSdkVersion",
            "I",
            Value::Int(sdk),
        )
        .unwrap();
    };
    set_sdk(&mut e, 21);
    let blank = e.new_action_intent(0).unwrap();
    exception(
        &mut e,
        app,
        Register::Reference(blank),
        "java/lang/IllegalArgumentException",
        "Service Intent must be explicit: Intent {  }",
    );
    let action = e.new_string("sample.ACTION").unwrap();
    let implicit = e.new_action_intent(action).unwrap();
    assign(&mut e, implicit, INTENT, "mFlags", "I", Value::Int(-1)).unwrap();
    exception(
        &mut e,
        app,
        Register::Reference(implicit),
        "java/lang/IllegalArgumentException",
        "Service Intent must be explicit: Intent { act=sample.ACTION flg=0xffffffff }",
    );
    set_sdk(&mut e, 20);
    assert!(
        matches!(call(&mut e,app,Register::Reference(implicit)),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("Debug.getCallers"))
    );
    for id in [implicit, blank] {
        assert_eq!(int(&mut e, id, INTENT, "mExtendedFlags").unwrap(), 0);
    }
}

#[test]
fn explicit_component_and_package_only_intents_are_prepared_before_service_lookup() {
    let (mut e, _, _, _, _, ctx) = application::context_fixture();
    e.properties = crate::java::bootstrap::concurrent_map::tests::fixture().properties;
    e.configure_ipc_cache_flags(crate::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })
    .unwrap();
    let explicit = instances::allocate(&mut e, INTENT, "Landroid/content/Intent;").unwrap();
    let mirror = e.intern_class("android/app/Application").unwrap();
    explicit_intent::initialize(
        &mut e,
        INTENT,
        "(Landroid/content/Context;Ljava/lang/Class;)V",
        explicit,
        &[ctx, mirror].map(Register::Reference),
    )
    .unwrap();
    let restricted = e.new_action_intent(0).unwrap();
    let other = e.new_string("other.package").unwrap();
    assign(
        &mut e,
        restricted,
        INTENT,
        "mPackage",
        STRING,
        Value::Reference(other),
    )
    .unwrap();
    for id in [explicit, restricted] {
        assign(&mut e, id, INTENT, "mExtendedFlags", "I", Value::Int(1)).unwrap();
        for _ in 0..2 {
            assert!(
                matches!(call(&mut e,ctx,Register::Reference(id)),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("BinderInternal.getContextObject()"))
            );
            assert_eq!(int(&mut e, id, INTENT, "mExtendedFlags").unwrap(), 5);
        }
    }
    assert!(matches!(
        call(&mut e, ctx, Register::Reference(other)),
        Err(Error::InvalidJavaObject(_))
    ));
}
