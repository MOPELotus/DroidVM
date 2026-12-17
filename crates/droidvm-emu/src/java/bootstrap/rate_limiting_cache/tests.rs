use super::*;
use crate::java::classes::State;

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e
}

fn entry(e: &mut Engine, id: u64) -> u64 {
    let Value::Reference(slot) = field(e, id, CACHE, "mCachedValue", REFERENCE).unwrap() else {
        panic!()
    };
    atomic::reference_get(e, slot).unwrap()
}

#[test]
fn single_fetch_constructor_skips_random_and_zero_period_refetches() {
    let mut e = fixture();
    let cache = e.new_rate_limiting_cache(10, None).unwrap();
    assert_eq!(
        e.java_methods.classes["java/lang/Math$RandomNumberGeneratorHolder"].state,
        State::Uninitialized
    );
    assert_eq!(
        field(&e, cache, CACHE, "mLimit", "I").unwrap(),
        Value::Int(1)
    );
    assert_eq!(entry(&mut e, cache), 0);
    let first = e.new_string("first").unwrap();
    assert_eq!(
        get(&mut e, cache, |_| Ok(13), |_| Ok(first)).unwrap(),
        first
    );
    assert_eq!(get(&mut e, cache, |_| Ok(22), |_| panic!()).unwrap(), first);
    assert_eq!(get(&mut e, cache, |_| Ok(23), |_| Ok(0)).unwrap(), 0);
    assert_eq!(get(&mut e, cache, |_| Ok(24), |_| panic!()).unwrap(), 0);
    let always = e.new_rate_limiting_cache(0, None).unwrap();
    assert_eq!(e.rate_limited_value(always, |_| Ok(first)).unwrap(), first);
    assert_eq!(e.rate_limited_value(always, |_| Ok(0)).unwrap(), 0);
}

#[test]
fn multi_fetch_window_reuses_the_counter_and_counts_failures() {
    let mut e = fixture();
    let cache = e.new_rate_limiting_cache(10, Some(3)).unwrap();
    let Value::Long(offset) = field(&e, cache, CACHE, "mRandomOffset", "J").unwrap() else {
        panic!()
    };
    assert!((0..5).contains(&offset));
    let a = e.new_string("one").unwrap();
    let b = e.new_string("two").unwrap();
    let at = |t| move |_: &mut Engine| Ok(t - offset);
    assert_eq!(get(&mut e, cache, at(107), |_| Ok(a)).unwrap(), a);
    let initial = entry(&mut e, cache);
    let counter = field(&e, initial, ENTRY, "count", COUNT).unwrap();
    assert_eq!(
        field(&e, initial, ENTRY, "timestamp", "J").unwrap(),
        Value::Long(100)
    );
    assert!(get(&mut e, cache, at(108), |_| Err(invalid())).is_err());
    assert_eq!(entry(&mut e, cache), initial);
    assert_eq!(get(&mut e, cache, at(109), |_| Ok(b)).unwrap(), b);
    let next = entry(&mut e, cache);
    assert_ne!(next, initial);
    assert_eq!(field(&e, next, ENTRY, "count", COUNT).unwrap(), counter);
    assert_eq!(get(&mut e, cache, at(109), |_| panic!()).unwrap(), b);
    assert_eq!(get(&mut e, cache, at(110), |_| Ok(a)).unwrap(), a);
    let refreshed = entry(&mut e, cache);
    assert_ne!(
        field(&e, refreshed, ENTRY, "count", COUNT).unwrap(),
        counter
    );
}

#[test]
fn negative_period_requires_nonzero_timestamp_and_failed_cas_returns_winner() {
    let mut e = fixture();
    let cache = e.new_rate_limiting_cache(-1, None).unwrap();
    let inner = e.new_string("inner").unwrap();
    let outer = e.new_string("outer").unwrap();
    assert_eq!(get(&mut e, cache, |_| Ok(0), |_| Ok(0)).unwrap(), 0);
    let result = get(
        &mut e,
        cache,
        |_| Ok(2),
        |e| {
            assert_eq!(get(e, cache, |_| Ok(3), |_| Ok(inner))?, inner);
            Ok(outer)
        },
    )
    .unwrap();
    assert_eq!(result, inner);
    assert_eq!(
        get(&mut e, cache, |_| panic!(), |_| panic!()).unwrap(),
        inner
    );
}

#[test]
fn zero_period_with_multiple_fetches_divides_after_fetching() {
    let mut e = fixture();
    let cache = e.new_rate_limiting_cache(0, Some(2)).unwrap();
    let mut calls = 0;
    let Err(Error::UncaughtJavaException { object }) = get(
        &mut e,
        cache,
        |_| Ok(8),
        |_| {
            calls += 1;
            Ok(0)
        },
    ) else {
        panic!()
    };
    assert_eq!(calls, 1);
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/ArithmeticException"
    );
    assert_eq!(entry(&mut e, cache), 0);
}
