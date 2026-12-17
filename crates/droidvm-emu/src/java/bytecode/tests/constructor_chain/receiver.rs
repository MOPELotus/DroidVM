use super::{install_boot_parent, new_child, Engine, Error, CHILD};
use crate::java::{arrays, bootstrap::process_name::bound_context, values::Value};

const INNER: &str = "android/app/LoadedApk$ReceiverDispatcher$InnerReceiver";

fn field(e: &Engine, id: u64, key: &str) -> Value {
    e.java_instances.values[&id]
        .fields
        .iter()
        .find_map(|((_, name, _), v)| (name == key).then(|| v.clone()))
        .unwrap()
}
fn reference(e: &Engine, id: u64, key: &str) -> u64 {
    let Value::Reference(value) = field(e, id, key) else {
        panic!("{key}")
    };
    value
}

fn published() -> (Engine, u64, u64, u64, u64, u64) {
    let (mut e, at, other, pkg, ctx, app) = bound_context();
    e.attach_application_context(app, ctx).unwrap();
    install_boot_parent(&mut e, "android/content/BroadcastReceiver", "V", 0);
    let receiver = new_child(&mut e).unwrap();
    assert!(e.primary_receiver_dispatcher(ctx, receiver, 0).is_err());
    e.publish_primary_application(at, pkg, ctx, app).unwrap();
    assert!(e.primary_receiver_dispatcher(other, receiver, 0).is_err());
    (e, at, pkg, ctx, app, receiver)
}

#[test]
fn primary_dispatcher_reuses_weak_local_binder_and_retains_registration_location() {
    let (mut e, at, pkg, ctx, app, receiver) = published();
    assert_ne!(reference(&e, at, "mInstrumentation"), 0);
    let binder = e.primary_receiver_dispatcher(ctx, receiver, 0).unwrap();
    let handler = reference(&e, at, "mH");
    assert_eq!(
        e.primary_receiver_dispatcher(ctx, receiver, handler)
            .unwrap(),
        binder
    );
    assert_eq!(e.java_instances.values[&binder].class, INNER);
    assert_eq!(reference(&e, binder, "mOwner"), binder);
    assert_eq!(reference(&e, binder, "mStrongRef"), 0);
    assert_eq!(
        reference(&e, binder, "mApplicationThread"),
        reference(&e, at, "mAppThread")
    );
    let weak = reference(&e, binder, "mDispatcher");
    let rd = reference(&e, weak, "referent");
    assert_eq!(reference(&e, rd, "mIIntentReceiver"), binder);
    assert_eq!(reference(&e, rd, "mContext"), app);
    assert_eq!(reference(&e, rd, "mReceiver"), receiver);
    assert_eq!(reference(&e, rd, "mActivityThread"), handler);
    assert_eq!(
        reference(&e, rd, "mInstrumentation"),
        reference(&e, at, "mInstrumentation")
    );
    assert_eq!(field(&e, rd, "mRegistered"), Value::Boolean(true));
    assert_eq!(field(&e, rd, "mForgotten"), Value::Boolean(false));
    let location = reference(&e, rd, "mLocation");
    assert_ne!(reference(&e, location, "backtrace"), 0);
    let maps = reference(&e, pkg, "mReceivers");
    let entries = reference(&e, maps, "mArray");
    assert_eq!(arrays::get_reference(&e, entries, 0).unwrap(), app);
    let map = arrays::get_reference(&e, entries, 1).unwrap();
    let values = reference(&e, map, "mArray");
    assert_eq!(arrays::get_reference(&e, values, 0).unwrap(), receiver);
    assert_eq!(arrays::get_reference(&e, values, 1).unwrap(), rd);
    let second = new_child(&mut e).unwrap();
    assert_ne!(
        e.primary_receiver_dispatcher(ctx, second, 0).unwrap(),
        binder
    );
    assert_eq!(field(&e, map, "mSize"), Value::Int(2));
    assert_eq!(
        e.primary_receiver_dispatcher(ctx, receiver, 0).unwrap(),
        binder
    );
}

#[test]
fn invalid_or_overridden_identity_keys_are_never_registered() {
    let (mut e, _, pkg, ctx, app, receiver) = published();
    for (r, h) in [(0, 0), (app, 0), (receiver, app)] {
        assert!(e.primary_receiver_dispatcher(ctx, r, h).is_err());
    }
    let mut method = super::ordinary("()I", 1, 1, &[0x0012, 0x000f]);
    method.name = "hashCode".into();
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    std::sync::Arc::make_mut(&mut class.definition)
        .methods
        .push(method);
    assert!(matches!(
        e.primary_receiver_dispatcher(ctx, receiver, 0),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    let maps = reference(&e, pkg, "mReceivers");
    assert_eq!(field(&e, maps, "mSize"), Value::Int(0));
}

#[test]
fn missing_registration_trace_releases_binder_and_leaves_no_dispatcher_entry() {
    let (mut e, _, pkg, ctx, _, receiver) = published();
    e.java_methods.execution_depth += 1;
    assert!(matches!(
        e.primary_receiver_dispatcher(ctx, receiver, 0),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    e.java_methods.execution_depth -= 1;
    let maps = reference(&e, pkg, "mReceivers");
    assert_eq!(field(&e, maps, "mSize"), Value::Int(0));
    let (&id, _) = e
        .java_instances
        .values
        .iter()
        .find(|(_, o)| o.class == INNER)
        .unwrap();
    let Value::Long(token) = field(&e, id, "mObject") else {
        panic!()
    };
    assert!(e.release_local_binder_holder(id, token as u64).is_err());
    assert_ne!(e.primary_receiver_dispatcher(ctx, receiver, 0).unwrap(), id);
}

#[test]
fn wrapper_registers_locally_before_attempting_ams_and_never_returns_a_fake_sticky_result() {
    use crate::java::{
        bootstrap::new_default,
        bytecode::{native_virtual::context, Register},
        native_methods::REGISTER_RECEIVER,
    };
    let (mut e, _, pkg, _, app, receiver) = published();
    e.properties = crate::java::bootstrap::concurrent_map::tests::fixture().properties;
    e.configure_ipc_cache_flags(crate::IpcCacheFlags {
        application_shared_memory_enabled: Some(false),
        pic_isolate_cache_by_uid: Some(false),
        pic_isolated_cache_statistics: Some(false),
        ..Default::default()
    })
    .unwrap();
    let filter = new_default(&mut e, CHILD, "Landroid/content/IntentFilter;").unwrap();
    let target = droidvm_apk::dex::MemberReference {
        owner: "Landroid/content/Context;".into(),
        name: "registerReceiver".into(),
        descriptor: REGISTER_RECEIVER.into(),
    };
    assert!(context::is_query(&target));
    let query =
        |e: &mut Engine, r, f| context::jni_query(e, &target, app, &[r, Register::Reference(f)]);
    let maps = reference(&e, pkg, "mReceivers");
    assert!(
        matches!(query(&mut e,Register::Word(0),filter), Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("BroadcastStickyCache"))
    );
    assert!(matches!(
        query(&mut e, Register::Reference(receiver), receiver),
        Err(Error::InvalidJavaObject(_))
    ));
    assert_eq!(field(&e, maps, "mSize"), Value::Int(0));
    for _ in 0..2 {
        assert!(
            matches!(query(&mut e,Register::Reference(receiver),filter), Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("BinderInternal.getContextObject()"))
        );
        assert_eq!(field(&e, maps, "mSize"), Value::Int(1));
        assert_eq!(
            e.java_instances
                .values
                .values()
                .filter(|o| o.class == INNER)
                .count(),
            1
        );
    }
}

#[test]
fn only_a_matching_handler_revives_a_forgotten_dispatcher() {
    let (mut e, at, _, ctx, _, receiver) = published();
    let binder = e.primary_receiver_dispatcher(ctx, receiver, 0).unwrap();
    let rd = reference(&e, reference(&e, binder, "mDispatcher"), "referent");
    let location = reference(&e, rd, "mLocation");
    crate::java::constructors::assign(
        &mut e,
        rd,
        "android/app/LoadedApk$ReceiverDispatcher",
        "mForgotten",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    let other = e.new_thread_handler(false).unwrap();
    let Err(Error::UncaughtJavaException { object }) =
        e.primary_receiver_dispatcher(ctx, receiver, other)
    else {
        panic!("expected differing handler exception")
    };
    let original = reference(&e, at, "mH");
    let hash = e.managed_identity_hash(receiver).unwrap();
    let old = e.managed_identity_hash(original).unwrap();
    let new = e.managed_identity_hash(other).unwrap();
    let expected=format!("Receiver test.Child@{hash:x} registered with differing handler (was Handler (android.app.ActivityThread$H) {{{old:x}}} now Handler (android.os.Handler) {{{new:x}}})");
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalStateException"
    );
    let message = crate::java::constructors::throwable::message(&mut e, object).unwrap();
    assert_eq!(
        crate::strings::contents(&e, message).unwrap().as_ref(),
        expected.encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(field(&e, rd, "mForgotten"), Value::Boolean(true));
    assert_eq!(
        e.primary_receiver_dispatcher(ctx, receiver, original)
            .unwrap(),
        binder
    );
    assert_eq!(field(&e, rd, "mForgotten"), Value::Boolean(false));
    assert_eq!(reference(&e, rd, "mLocation"), location);
}
