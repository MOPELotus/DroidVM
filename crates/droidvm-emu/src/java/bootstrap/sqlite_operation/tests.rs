use super::*;
use std::time::Duration;
fn fixture() -> Engine {
    let mut e = super::super::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_java_format_locale("CHINA").unwrap();
    e.configure_clock(Duration::from_secs(8000), Duration::from_millis(123))
        .unwrap();
    e
}
fn field(e: &Engine, id: u64, name: &str) -> Value {
    let object = &e.java_instances.values[&id];
    object
        .fields
        .iter()
        .find(|((c, n, _), _)| c == &object.class && n == name)
        .unwrap()
        .1
        .clone()
}
fn reference(e: &Engine, id: u64, name: &str) -> u64 {
    let Value::Reference(id) = field(e, id, name) else {
        panic!()
    };
    assert_ne!(id, 0);
    id
}
#[test]
fn connection_constructor_builds_only_one_operation_and_two_empty_arrays() {
    let mut e = fixture();
    let mut log = 0;
    let connection = construct(&mut e, &[CONNECTION], |e, id, _| {
        log = new_log(e, id)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(reference(&e, log, "this$0"), connection);
    assert_eq!(field(&e, log, "mIndex"), Value::Int(-1));
    assert_eq!(field(&e, log, "mGeneration"), Value::Int(0));
    assert_eq!(field(&e, log, "mResultLong"), Value::Long(i64::MIN));
    let transaction = reference(&e, log, "mTransaction");
    assert_eq!(reference(&e, transaction, "this$0"), connection);
    assert_eq!(field(&e, transaction, "mResultLong"), Value::Long(0));
    assert_eq!(field(&e, transaction, "mStartTime"), Value::Long(0));
    let ring = reference(&e, log, "mLongOperations");
    assert_eq!(field(&e, ring, "mCursor"), Value::Long(0));
    assert_eq!(reference(&e, reference(&e, ring, "mNewItem"), "f$0"), log);
    for (array, len) in [
        (reference(&e, log, "mOperations"), 20),
        (reference(&e, ring, "mBuffer"), 10),
    ] {
        assert_eq!(arrays::descriptor(&e, array), Some(OPS));
        assert_eq!(arrays::length(&e, array).unwrap(), len);
        for index in 0..len {
            assert_eq!(arrays::get_reference(&e, array, index as i32).unwrap(), 0);
        }
    }
    assert_eq!(
        e.java_instances
            .values
            .values()
            .filter(|v| v.class == OP)
            .count(),
        1
    );
    let rate = reference(&e, log, "mLongLimiter");
    assert_eq!(
        field(&e, rate, "mCreationUptimeMs"),
        Value::Long(-2_999_877)
    );
    assert_eq!(field(&e, rate, "mMsPerCredit"), Value::Long(300_000));
    assert_eq!(field(&e, rate, "mMaxCredits"), Value::Int(10));
    assert_eq!(field(&e, rate, "mSpent"), Value::Long(0));
}
#[test]
fn array_does_not_initialize_component_and_transactions_share_a_us_formatter() {
    let mut e = fixture();
    arrays::allocate(&mut e, CONNECTION, OPS, 0).unwrap();
    assert_eq!(
        e.java_methods.classes[OP].state,
        classes::State::Uninitialized
    );
    assert!(new_log(&mut e, 0).is_err());
    let connection = construct(&mut e, &[CONNECTION], |_, _, _| Ok(())).unwrap();
    let mut previous = None;
    for _ in 0..2 {
        let log = new_log(&mut e, connection).unwrap();
        let Value::Reference(formatter) =
            e.java_methods.classes[OP].fields[&("sDateTime".into(), TIME.into())]
        else {
            panic!()
        };
        assert_eq!(
            field(&e, formatter, "locale"),
            e.java_methods.classes["java/util/Locale"].fields
                [&("US".into(), "Ljava/util/Locale;".into())]
        );
        assert!(e
            .date_time_formatter_description(formatter)
            .unwrap()
            .ends_with("Fraction(NanoOfSecond,3,3)"));
        let transaction = reference(&e, log, "mTransaction");
        if let Some((f, t)) = previous {
            assert_eq!(f, formatter);
            assert_ne!(t, transaction);
        }
        previous = Some((formatter, transaction));
    }
}

#[test]
fn primary_open_logs_guest_time_before_requesting_native_sqlite() {
    use crate::java::{bootstrap::sqlite_connection, monitor};
    for trace in [None, Some(false), Some(true)] {
        let mut e = fixture();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[
            "user.language=en".into()
        ]))
        .unwrap();
        e.configure_application_uid(10_000).unwrap();
        e.configure_build_debuggable(false).unwrap();
        e.configure_android_log("example", Some(4)).unwrap();
        if let Some(enabled) = trace {
            e.configure_database_trace_enabled(enabled).unwrap();
        }
        let path = e.new_string(":memory:").unwrap();
        let source = e.new_sqlite_configuration(path, 1).unwrap();
        let pool = e.new_sqlite_connection_pool(source).unwrap();
        let err = sqlite_connection::open(&mut e, pool, source, 7, true).unwrap_err();
        match trace {
            None => assert!(
                matches!(err,Error::DeviceProfile(ref msg) if msg.contains("database trace")),
                "{err:?}"
            ),
            Some(true) => assert!(
                matches!(err,Error::JavaLinkingUnavailable(ref msg) if msg.contains("asyncTraceBegin")),
                "{err:?}"
            ),
            Some(false) => assert!(
                matches!(err,Error::JavaLinkingUnavailable(ref msg) if msg=="SQLiteConnection.nativeOpen"),
                "{err:?}"
            ),
        }
        let (&connection, obj) = e
            .java_instances
            .values
            .iter()
            .find(|(_, obj)| obj.class == CONNECTION)
            .unwrap();
        assert_eq!(obj.construction, Construction::Complete);
        assert_eq!(reference(&e, connection, "mPool"), pool);
        assert_ne!(reference(&e, connection, "mConfiguration"), source);
        assert_eq!(field(&e, connection, "mConnectionId"), Value::Int(7));
        assert_eq!(
            field(&e, connection, "mIsPrimaryConnection"),
            Value::Boolean(true)
        );
        assert_eq!(
            field(&e, connection, "mIsReadOnlyConnection"),
            Value::Boolean(true)
        );
        assert_eq!(field(&e, connection, "mConnectionPtr"), Value::Long(0));
        let cache = reference(&e, connection, "mPreparedStatementCache");
        assert_eq!(reference(&e, cache, "this$0"), connection);
        let guard = reference(&e, connection, "mCloseGuard");
        let stack = reference(&e, guard, "closerNameOrAllocationInfo");
        let closer = crate::java::constructors::throwable::message(&mut e, stack).unwrap();
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, closer).unwrap()).unwrap(),
            "Explicit termination method 'SQLiteConnection.close' not called"
        );
        let log = reference(&e, connection, "mRecentOperations");
        let slots = reference(&e, log, "mOperations");
        assert!(monitor::unlocked(&e, slots).unwrap());
        assert_eq!(field(&e, log, "mGeneration"), Value::Int(1));
        assert_eq!(field(&e, log, "mIndex"), Value::Int(0));
        let op = arrays::get_reference(&e, slots, 0).unwrap();
        assert_eq!(reference(&e, op, "this$0"), connection);
        assert_eq!(field(&e, op, "mCookie"), Value::Int(0));
        assert_eq!(field(&e, op, "mStartWallTime"), Value::Long(8_000_000));
        assert_eq!(field(&e, op, "mStartTime"), Value::Long(123));
        assert_eq!(field(&e, op, "mEndTime"), Value::Long(i64::MIN));
        assert_eq!(
            field(&e, op, "mTraced"),
            Value::Boolean(trace == Some(true))
        );
        let kind = reference(&e, op, "mKind");
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, kind).unwrap()).unwrap(),
            "open"
        );
        assert_eq!(field(&e, op, "mSql"), Value::Reference(0));
        assert_eq!(field(&e, op, "mBindArgs"), Value::Reference(0));
        assert_eq!(arrays::get_reference(&e, slots, 1).unwrap(), 0);
    }
}
mod statements;
