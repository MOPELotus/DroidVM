use super::*;
use std::collections::HashSet;

pub(super) fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e
}

#[test]
fn manager_initializes_a_fresh_guest_map_and_one_event_logger() {
    let mut e = fixture();
    let before = system_clock::sample_engine(&e, "elapsedRealtime").unwrap() as i64;
    classes::initialize_engine(&mut e, OWNER, 1).unwrap();
    let after = system_clock::sample_engine(&e, "elapsedRealtime").unwrap() as i64;
    let field = |name: &str, ty: &str| {
        e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())].clone()
    };
    assert_eq!(
        field("GET_SERVICE_SLOW_THRESHOLD_US_CORE", "J"),
        Value::Long(10_000)
    );
    assert_eq!(
        field("GET_SERVICE_SLOW_THRESHOLD_US_NON_CORE", "J"),
        Value::Long(50_000)
    );
    assert_eq!(
        field("GET_SERVICE_LOG_EVERY_CALLS_CORE", "I"),
        Value::Int(100)
    );
    assert_eq!(
        field("GET_SERVICE_LOG_EVERY_CALLS_NON_CORE", "I"),
        Value::Int(200)
    );
    assert_eq!(field("sCache$ravenwood", MAP), Value::Reference(0));
    let Value::Reference(cache) = field("sCache", MAP) else {
        panic!()
    };
    assert_eq!(array_map::size(&e, cache).unwrap(), 0);
    let Value::Reference(id) = field("sStatLogger", LOGGER_T) else {
        panic!()
    };
    let log = |name: &str, ty: &str| {
        e.java_instances.values[&id].fields[&(LOGGER.into(), name.into(), ty.into())].clone()
    };
    assert_ne!(log("mLock", OBJECT), field("sLock", OBJECT));
    let Value::Long(next) = log("mNextTickTime", "J") else {
        panic!()
    };
    assert!((before + 1000..=after + 1000).contains(&next));
    assert_eq!(log("SIZE", "I"), Value::Int(1));
    let Value::Reference(labels) = log("mLabels", LABELS) else {
        panic!()
    };
    let name = arrays::get_reference(&e, labels, 0).unwrap();
    assert_eq!(
        crate::strings::contents(&e, name).unwrap().as_ref(),
        "getService()".encode_utf16().collect::<Vec<_>>()
    );
    let mut seen = HashSet::new();
    for (key, ty) in [
        ("mCountStats", "[I"),
        ("mDurationStats", "[J"),
        ("mCallsPerSecond", "[I"),
        ("mDurationPerSecond", "[J"),
        ("mMaxCallsPerSecond", "[I"),
        ("mMaxDurationPerSecond", "[J"),
        ("mMaxDurationStats", "[J"),
    ] {
        let Value::Reference(array) = log(key, ty) else {
            panic!()
        };
        assert!(seen.insert(array));
        assert_eq!(arrays::length(&e, array).unwrap(), 1);
        assert!(arrays::primitive_bytes(&e, array)
            .unwrap()
            .iter()
            .all(|&v| v == 0));
    }
}
