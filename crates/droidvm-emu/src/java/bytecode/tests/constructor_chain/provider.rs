//! DEX `ContentProvider` subclasses constructed through their real boot parent.
use super::*;
use crate::java::{
    application::context_fixture,
    arrays,
    bootstrap::{
        self,
        provider::{ATTACH, OWNER},
    },
    constructors::assign,
    values::Value,
};

const INFO: &str = "android/content/pm/ProviderInfo";
const STRING: &str = "Ljava/lang/String;";

fn setup(units: &[u16], skip: bool) -> (Engine, u64, u64) {
    let (mut e, _, _, _, _, ctx) = context_fixture();
    install_boot_parent(&mut e, OWNER, "V", 0);
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let methods = &mut Arc::get_mut(&mut class.definition).unwrap().methods;
    let mut method = ordinary("()Z", 2, 1, units);
    method.access_flags = 1;
    method.name = "onCreate".into();
    method.code.as_mut().unwrap().outgoing = 1;
    methods.push(method);
    if skip {
        let mut method = ordinary(ATTACH, 3, 3, &[0x000e]);
        method.access_flags = 1;
        method.name = "attachInfo".into();
        methods.push(method);
    }
    let provider = new_child(&mut e).unwrap();
    assert_ne!(provider, 0);
    (e, provider, ctx)
}
fn bind(e: &mut Engine) {
    e.bind_cached_service_index("appops", 1).unwrap();
    e.register_missing_cached_service("appops").unwrap();
    e.configure_build_debuggable(false).unwrap();
}
fn field<'a>(e: &'a Engine, id: u64, name: &str) -> &'a Value {
    e.java_instances.values[&id]
        .fields
        .iter()
        .find(|((owner, n, _), _)| owner == OWNER && n == name)
        .unwrap()
        .1
}
fn reference(e: &Engine, id: u64, name: &str) -> u64 {
    let Value::Reference(value) = *field(e, id, name) else {
        panic!()
    };
    value
}
#[test]
fn callback_observes_context_can_return_false_and_is_not_repeated() {
    // v1.getContext(), throw if null, otherwise return false.
    let (mut e, id, ctx) = setup(
        &[
            0x106e, 0, 1, 0x000c, 0x0039, 4, 0x0012, 0x0027, 0x0012, 0x000f,
        ],
        false,
    );
    e.java_methods.classes.get_mut(CHILD).unwrap().source =
        Some(Arc::new(bootstrap_method_source(
            "Landroid/content/ContentProvider;",
            "getContext",
            "Landroid/content/Context;",
            "L",
        )));
    bind(&mut e);
    let before = e.main_log.records().len();
    e.attach_provider_info(id, ctx, 0).unwrap();
    assert_eq!(reference(&e, id, "mContext"), ctx);
    assert_eq!(field(&e, id, "mMyUid"), &Value::Int(10000));
    assert_eq!(field(&e, id, "mNoPerms"), &Value::Boolean(false));
    assert_eq!(e.main_log.records().len(), before + 1);
    assert_eq!(
        e.main_log.records().back().unwrap(),
        b"\x05SystemServiceRegistry\0No service published for: appops\0"
    );
    let first = reference(&e, id, "mCallingAttributionSource");
    e.thread_local_set(first, ctx).unwrap();
    e.attach_provider_info(id, 0, 0).unwrap();
    let second = reference(&e, id, "mCallingAttributionSource");
    assert_ne!(first, second);
    assert_eq!(e.thread_local_get(first).unwrap(), ctx);
    assert_eq!(e.thread_local_get(second).unwrap(), 0);
    assert_eq!(reference(&e, id, "mContext"), ctx);
    assert_eq!(e.main_log.records().len(), before + 1);
}

#[test]
fn metadata_preserves_permissions_export_and_authority_split() {
    for (raw, parts) in [
        ("single", None),
        (";x;;y;;", Some(vec!["", "x", "", "y"])),
        (";;", Some(vec![])),
    ] {
        let (mut e, id, ctx) = setup(&[0x1012, 0x000f], false);
        bind(&mut e);
        let info =
            bootstrap::new_default(&mut e, INFO, "Landroid/content/pm/ProviderInfo;").unwrap();
        let r = e.new_string("read").unwrap();
        let w = e.new_string("write").unwrap();
        let authority = e.new_string(raw).unwrap();
        for (name, value) in [
            ("authority", authority),
            ("readPermission", r),
            ("writePermission", w),
        ] {
            assign(&mut e, info, INFO, name, STRING, Value::Reference(value)).unwrap();
        }
        assign(
            &mut e,
            info,
            "android/content/pm/ComponentInfo",
            "exported",
            "Z",
            Value::Boolean(true),
        )
        .unwrap();
        assign(&mut e, info, INFO, "flags", "I", Value::Int(0x4000_0000)).unwrap();
        e.attach_provider_info(id, ctx, info).unwrap();
        assert_eq!(reference(&e, id, "mReadPermission"), r);
        assert_eq!(reference(&e, id, "mWritePermission"), w);
        assert_eq!(reference(&e, id, "mPathPermissions"), 0);
        assert_eq!(field(&e, id, "mExported"), &Value::Boolean(true));
        assert_eq!(field(&e, id, "mSingleUser"), &Value::Boolean(true));
        assert_eq!(field(&e, id, "mSystemUserOnly"), &Value::Boolean(false));
        let list = reference(&e, id, "mAuthorities");
        if let Some(parts) = parts {
            assert_eq!(reference(&e, id, "mAuthority"), 0);
            assert_eq!(arrays::length(&e, list).unwrap(), parts.len());
            for (i, part) in parts.iter().enumerate() {
                let value = arrays::get_reference(&e, list, i as i32).unwrap();
                assert_eq!(
                    crate::strings::contents(&e, value).unwrap().as_ref(),
                    part.encode_utf16().collect::<Vec<_>>()
                );
            }
        } else {
            assert_eq!(reference(&e, id, "mAuthority"), authority);
            assert_eq!(list, 0);
        }
    }
}

#[test]
fn service_miss_and_unknown_build_do_not_run_the_throwing_callback() {
    let (mut e, id, ctx) = setup(&[0x0012, 0x0027], false);
    assert!(matches!(
        e.attach_provider_info(id, ctx, 0),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(reference(&e, id, "mContext"), ctx);
    assert_eq!(field(&e, id, "mMyUid"), &Value::Int(0));
    assert_eq!(jni::pending(&e), None);
    let (mut e, id, _) = setup(&[0x0012, 0x0027], false);
    assert!(matches!(
        e.attach_provider_info(id, 0, 0),
        Err(Error::DeviceProfile(_))
    ));
    assert_eq!(field(&e, id, "mMyUid"), &Value::Int(10000));
    e.configure_build_debuggable(true).unwrap();
    assert!(e.configure_build_debuggable(false).is_err());
    assert!(matches!(
        e.attach_provider_info(id, 0, 0),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}

#[test]
fn failed_callback_keeps_attached_state_and_original_exception() {
    let (mut e, id, ctx) = setup(&[0x0012, 0x0027], false);
    bind(&mut e);
    let Err(Error::UncaughtJavaException { object }) = e.attach_provider_info(id, ctx, 0) else {
        panic!()
    };
    assert_eq!(jni::pending(&e), Some(object));
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(reference(&e, id, "mContext"), ctx);
    assert!(matches!(
        e.attach_provider_info(id, ctx, 0),
        Err(Error::JniContext(_))
    ));
    assert_eq!(jni::pending(&e), Some(object));
}

#[test]
fn public_override_without_super_has_no_framework_effects() {
    let (mut e, id, ctx) = setup(&[0x0012, 0x0027], true);
    assert!(e.attach_provider_info(id, ctx, ctx).is_err());
    e.attach_provider_info(id, ctx, 0).unwrap();
    assert_eq!(reference(&e, id, "mContext"), 0);
    assert_eq!(reference(&e, id, "mCallingAttributionSource"), 0);
    assert_eq!(e.java_methods.execution_steps, 1);
}
