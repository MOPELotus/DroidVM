use super::*;

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e
}

#[test]
fn before_context_lookup_binder_internal_installs_one_finalizable_weak_watcher() {
    let mut e = fixture();
    assert!(matches!(
        e.binder_context_object(),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    let field = |name: &str, ty: &str| {
        let Value::Reference(id) = e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        assert_ne!(id, 0);
        id
    };
    let weak = field("sGcWatcher", WEAK);
    let tmp = field("sTmpWatchers", RUNNABLES);
    let list = field("sGcWatchers", LIST);
    let delegate = field(
        "sBinderProxyCountEventListenerDelegate",
        &format!("L{DELEGATE};"),
    );
    assert_eq!(e.java_instances.values[&delegate].class, DELEGATE);
    assert_eq!(e.java_instances.values[&list].class, "java/util/ArrayList");
    assert_eq!(arrays::length(&e, tmp).unwrap(), 1);
    assert_eq!(arrays::get_reference(&e, tmp, 0).unwrap(), 0);
    let get = MemberReference {
        owner: WEAK.into(),
        name: "get".into(),
        descriptor: "()Ljava/lang/Object;".into(),
    };
    let watcher = crate::java::bootstrap::reference::get(&mut e, &get, weak).unwrap();
    assert_eq!(e.java_instances.values[&watcher].class, WATCHER);
    assert!(e.java_instances.values[&watcher].finalizer.is_some());
    let count = e.java_instances.values.len();
    assert!(e.binder_context_object().is_err());
    assert_eq!(e.java_instances.values.len(), count);
}

#[test]
fn handle_zero_is_per_engine_and_rejects_missing_replaced_or_released_objects() {
    let mut e = fixture();
    let context = e.new_local_binder(0).unwrap();
    let other = e.new_local_binder(0).unwrap();
    let key = e.new_string("activity").unwrap();
    for id in [0, key] {
        assert!(e.configure_binder_context_object(id).is_err());
    }
    e.configure_binder_context_object(context).unwrap();
    assert!(e.configure_binder_context_object(other).is_err());
    e.init_binder_service_cache(&[(key, other)]).unwrap();
    assert_eq!(e.service_manager_get_service(key).unwrap(), other);
    assert_eq!(
        e.java_methods.classes[OWNER].state,
        classes::State::Uninitialized
    );
    assert_eq!(e.binder_context_object().unwrap(), context);
    assert!(fixture().binder_context_object().is_err());
    let Value::Long(token) = e.java_instances.values[&context].fields
        [&("android/os/Binder".into(), "mObject".into(), "J".into())]
    else {
        panic!()
    };
    e.release_local_binder_holder(context, token as u64)
        .unwrap();
    assert!(matches!(
        e.binder_context_object(),
        Err(Error::InvalidJavaObject(_))
    ));
    assert_eq!(e.service_manager_get_service(key).unwrap(), other);
}
