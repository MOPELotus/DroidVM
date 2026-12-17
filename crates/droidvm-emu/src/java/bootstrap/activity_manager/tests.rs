use super::*;
use crate::java::{classes::State, values::Value};

fn fixture() -> Engine {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e.configure_application_uid(10_000).unwrap();
    e.configure_ipc_cache_flags(crate::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })
    .unwrap();
    e
}

#[test]
fn initialization_publishes_four_caches_and_a_lazy_service() {
    let mut e = fixture();
    let id = holder(&mut e).unwrap();
    let fields = &e.java_methods.classes[OWNER].fields;
    assert_eq!(
        fields[&("sSystemReady".into(), "Z".into())],
        Value::Boolean(false)
    );
    assert_eq!(
        fields[&("sCurrentUser$ravenwood".into(), "I".into())],
        Value::Int(-10_000)
    );
    assert_eq!(
        fields[&("DEVELOPMENT_FORCE_LOW_RAM".into(), "Z".into())],
        Value::Boolean(false)
    );
    let reference = |name: &str, ty: &str| {
        let Value::Reference(value) = fields[&(name.into(), ty.into())] else {
            panic!()
        };
        assert_ne!(value, 0);
        value
    };
    let mut ids = std::collections::HashSet::new();
    for (field, limit) in [
        ("mRunningProcessesCache", 4),
        ("mErrorProcessesCache", 2),
        ("mMemoryInfoCache", 1),
        ("mMyMemoryStateCache", 2),
    ] {
        let cache = reference(field, RATE);
        assert!(ids.insert(cache));
        let object = &e.java_instances.values[&cache];
        assert_eq!(
            object.fields[&(object.class.clone(), "mPeriodMillis".into(), "J".into())],
            Value::Long(10)
        );
        assert_eq!(
            object.fields[&(object.class.clone(), "mLimit".into(), "I".into())],
            Value::Int(limit)
        );
    }
    let query = reference("mGetCurrentUserIdQuery", QUERY);
    let current = reference("mGetCurrentUserIdCache", "Landroid/os/IpcDataCache;");
    assert_eq!(
        e.java_instances.values[&current].fields[&(
            "android/app/PropertyInvalidatedCache".into(),
            "mComputer".into(),
            "Landroid/app/PropertyInvalidatedCache$QueryHandler;".into()
        )],
        Value::Reference(query)
    );
    assert_eq!(
        e.java_instances.values[&id].class,
        "android/app/ActivityManager$4"
    );
    assert_eq!(
        e.java_methods.classes["android/os/ServiceManager"].state,
        State::Uninitialized
    );
    let count = e.java_instances.values.len();
    assert_eq!(holder(&mut e).unwrap(), id);
    assert_eq!(e.java_instances.values.len(), count);
}

#[test]
fn failed_service_creation_retries_without_publishing_a_raw_binder() {
    let mut e = fixture();
    let Err(Error::JavaLinkingUnavailable(reason)) = e.activity_manager_service() else {
        panic!()
    };
    assert!(
        reason.contains("BinderInternal.getContextObject()"),
        "{reason}"
    );
    let key = e.new_string("activity").unwrap();
    let binder = e.new_local_binder(0).unwrap();
    e.init_binder_service_cache(&[(key, binder)]).unwrap();
    for _ in 0..2 {
        let Err(Error::JavaLinkingUnavailable(reason)) = e.activity_manager_service() else {
            panic!()
        };
        assert!(
            reason.contains("IActivityManager.Stub.asInterface"),
            "{reason}"
        );
    }
    let id = holder(&mut e).unwrap();
    assert_eq!(
        e.java_instances.values[&id].fields[&(
            SINGLETON.into(),
            "mInstance".into(),
            "Ljava/lang/Object;".into()
        )],
        Value::Reference(0)
    );
}
