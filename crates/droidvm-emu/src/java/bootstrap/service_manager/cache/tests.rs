use super::super::tests::fixture;
use super::*;

#[test]
fn cached_local_binders_keep_identity_and_resolve_equal_and_colliding_names() {
    let mut e = fixture();
    let activity = e.new_string("activity").unwrap();
    let known = e.new_string("activity").unwrap();
    let a = e.new_string("Aa").unwrap();
    let b = e.new_string("BB").unwrap();
    let absent = e.new_string("unavailable").unwrap();
    let first = e.new_local_binder(0).unwrap();
    let second = e.new_local_binder(0).unwrap();
    assert_ne!(activity, known);
    assert_eq!(
        strings::hash_code(&mut e, a).unwrap(),
        strings::hash_code(&mut e, b).unwrap()
    );
    assert!(matches!(
        e.service_manager_get_service(activity),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    e.init_binder_service_cache(&[]).unwrap();
    e.init_binder_service_cache(&[(activity, first), (b, second), (a, first), (absent, 0)])
        .unwrap();
    for (key, value) in [(known, first), (a, first), (b, second)] {
        assert_eq!(e.service_manager_get_service(key).unwrap(), value);
    }
    assert!(matches!(
        e.service_manager_get_service(absent),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    let Err(Error::UncaughtJavaException { object }) = e.init_binder_service_cache(&[]) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    let text = throwable::message(&mut e, object).unwrap();
    assert_eq!(
        strings::contents(&e, text).unwrap().as_ref(),
        "setServiceCache may only be called once"
            .encode_utf16()
            .collect::<Vec<_>>()
    );
    let mut other = fixture();
    let name = other.new_string("activity").unwrap();
    assert!(matches!(
        other.service_manager_get_service(name),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}

#[test]
fn invalid_maps_do_not_publish_entries_and_released_holders_are_rejected() {
    let mut e = fixture();
    let a = e.new_string("activity").unwrap();
    let b = e.new_string("activity").unwrap();
    let other = e.new_string("package").unwrap();
    let first = e.new_local_binder(0).unwrap();
    for bad in [
        [(a, first), (b, first)],
        [(a, first), (other, a)],
        [(a, first), (first, first)],
    ] {
        assert!(e.init_binder_service_cache(&bad).is_err());
        let id = cache(&mut e).unwrap();
        assert_eq!(array_map::size(&e, id).unwrap(), 0);
    }
    e.init_binder_service_cache(&[(a, first)]).unwrap();
    let Value::Long(token) = e.java_instances.values[&first].fields
        [&("android/os/Binder".into(), "mObject".into(), "J".into())]
    else {
        panic!()
    };
    e.release_local_binder_holder(first, token as u64).unwrap();
    assert!(matches!(
        e.service_manager_get_service(a),
        Err(Error::InvalidJavaObject(_))
    ));
}
