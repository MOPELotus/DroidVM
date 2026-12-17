use super::*;
use crate::java::{arrays, constructors::throwable, monitor};
use std::time::Duration;

fn field(e: &Engine, id: u64, name: &str) -> Value {
    let obj = &e.java_instances.values[&id];
    obj.fields
        .iter()
        .find(|((c, n, _), _)| *c == obj.class && n == name)
        .unwrap()
        .1
        .clone()
}

fn reference(e: &Engine, id: u64, name: &str) -> u64 {
    let Value::Reference(r) = field(e, id, name) else {
        panic!()
    };
    assert_ne!(r, 0);
    r
}

fn paused(priority: u8) -> (Engine, u64, u64, u64) {
    let mut e = super::tests::engine(priority);
    e.configure_clock(Duration::from_secs(8_000), Duration::from_millis(123))
        .unwrap();
    e.configure_java_format_locale("US").unwrap();
    e.configure_database_trace_enabled(false).unwrap();
    let path = e.new_string("/db/a@host.db").unwrap();
    let source = e.new_sqlite_configuration(path, 1).unwrap();
    let pool = e.new_sqlite_connection_pool(source).unwrap();
    let err = open(&mut e, pool, source, 0, true).unwrap_err();
    assert!(
        matches!(err,Error::JavaLinkingUnavailable(ref s) if s=="SQLiteConnection.nativeOpen"),
        "{err:?}"
    );
    let id = *e
        .java_instances
        .values
        .iter()
        .find(|(_, v)| v.class == OWNER)
        .unwrap()
        .0;
    let log = reference(&e, id, "mRecentOperations");
    (e, pool, id, log)
}

fn count(e: &mut Engine, pool: u64, name: &str) -> i64 {
    let id = reference(e, pool, name);
    e.atomic_long_value(id).unwrap()
}

#[test]
fn guest_throw_runs_finally_but_only_sqlite_exceptions_dispose_the_guard() {
    for (ty, disposed) in [
        (throwable::SQLITE, true),
        ("android/database/SQLException", false),
    ] {
        let (mut e, pool, id, log) = paused(4);
        let guard = reference(&e, id, "mCloseGuard");
        let stack = reference(&e, guard, "closerNameOrAllocationInfo");
        let slots = reference(&e, log, "mOperations");
        let op = arrays::get_reference(&e, slots, 0).unwrap();
        assert_eq!(field(&e, op, "mFinished"), Value::Boolean(false));
        for stale in [1, 256] {
            end_open(&mut e, log, stale).unwrap();
            assert_eq!(count(&mut e, pool, "mTotalStatementsCount"), 0);
        }
        e.configure_clock(Duration::ZERO, Duration::from_millis(222))
            .unwrap();
        let object =
            throwable::construct_native(&mut e, ty, throwable::Message::Text("open failed"))
                .unwrap();
        let result = finish_native_open(
            &mut e,
            id,
            log,
            0,
            Err(Error::UncaughtJavaException { object }),
        );
        assert!(matches!(result,Err(Error::UncaughtJavaException{object:r}) if r==object));
        assert_eq!(
            field(&e, guard, "closerNameOrAllocationInfo"),
            Value::Reference(if disposed { 0 } else { stack })
        );
        assert_eq!(field(&e, id, "mConnectionPtr"), Value::Long(0));
        assert_eq!(field(&e, op, "mException"), Value::Reference(0));
        assert_eq!(field(&e, op, "mFinished"), Value::Boolean(true));
        assert_eq!(field(&e, op, "mEndTime"), Value::Long(222));
        assert_eq!(count(&mut e, pool, "mTotalStatementsTime"), 99);
        assert_eq!(count(&mut e, pool, "mTotalStatementsCount"), 1);
        assert!(monitor::unlocked(&e, slots).unwrap());
    }
}

#[test]
fn elapsed_thresholds_use_guest_uptime_and_save_an_independent_long_operation() {
    for elapsed in [1999, 2000, 2001] {
        let (mut e, pool, _, log) = paused(2);
        e.properties
            .test_property("db.log.slow_query_threshold", "3000")
            .unwrap();
        e.properties
            .test_property("db.log.slow_query_threshold.110123", "0x7d0")
            .unwrap();
        e.configure_clock(Duration::ZERO, Duration::from_millis(123 + elapsed))
            .unwrap();
        end_open(&mut e, log, 0).unwrap();
        assert_eq!(count(&mut e, pool, "mTotalStatementsTime"), elapsed as i64);
        let ring = reference(&e, log, "mLongOperations");
        let limiter = reference(&e, log, "mLongLimiter");
        let is_long = elapsed > 2000;
        assert_eq!(
            field(&e, log, "mTotalLongOperations"),
            Value::Int(i32::from(is_long))
        );
        assert_eq!(field(&e, ring, "mCursor"), Value::Long(i64::from(is_long)));
        assert_eq!(
            field(&e, limiter, "mSpent"),
            Value::Long(i64::from(is_long))
        );
        if is_long {
            let slot = arrays::get_reference(&e, reference(&e, ring, "mBuffer"), 0).unwrap();
            let op = arrays::get_reference(&e, reference(&e, log, "mOperations"), 0).unwrap();
            assert_ne!(op, slot);
            for name in [
                "mCookie",
                "mFinished",
                "mKind",
                "mEndTime",
                "mStartTime",
                "mResultLong",
                "mBindArgs",
            ] {
                assert_eq!(field(&e, op, name), field(&e, slot, name));
            }
        }
        let mut expected = vec![];
        if is_long {
            expected.push(b"\x04SQLiteConnection\0Long db operation: /db/XX@YY\0".to_vec());
        }
        if elapsed >= 2000 {
            expected.push(
                format!(
                    "\x03SQLiteConnection\0open took {elapsed}ms - succeeded, path=/db/a@host.db\0"
                )
                .into_bytes(),
            );
        }
        assert_eq!(e.main_log.records(), &expected);
    }
}

#[test]
fn cannot_open_wraps_the_native_exception_before_cleanup() {
    let (mut e, pool, id, log) = paused(4);
    e.mount_writable(b"/db").unwrap();
    let cause = throwable::construct_native(
        &mut e,
        throwable::SQLITE_CANT_OPEN,
        throwable::Message::Text("unable"),
    )
    .unwrap();
    let Err(Error::UncaughtJavaException { object }) = finish_native_open(
        &mut e,
        id,
        log,
        0,
        Err(Error::UncaughtJavaException { object: cause }),
    ) else {
        panic!()
    };
    assert_ne!(object, cause);
    let ex = &e.java_instances.values[&object];
    assert_eq!(ex.class, throwable::SQLITE_CANT_OPEN);
    assert_eq!(
        ex.fields[&(
            "java/lang/Throwable".into(),
            "cause".into(),
            "Ljava/lang/Throwable;".into()
        )],
        Value::Reference(cause)
    );
    let msg = throwable::message(&mut e, object).unwrap();
    assert_eq!(String::from_utf16(&crate::strings::contents(&e,msg).unwrap()).unwrap(),
        "Cannot open database [unable] '/db/a@host.db' with flags 0x1: File /db/a@host.db doesn't exist");
    let guard = reference(&e, id, "mCloseGuard");
    assert_eq!(
        field(&e, guard, "closerNameOrAllocationInfo"),
        Value::Reference(0)
    );
    assert_eq!(count(&mut e, pool, "mTotalStatementsCount"), 1);
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn configured_guest_connection_is_usable_and_failed_reopen_releases_its_handle() {
    use sha2::{Digest, Sha256};
    let (mut e, pool, _, _) = paused(4);
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let path = e.new_string(":memory:").unwrap();
    let source = e.new_sqlite_configuration(path, 0x1000_0000).unwrap();
    let connection = open(&mut e, pool, source, 1, true).unwrap();
    assert_eq!(count(&mut e, pool, "mTotalStatementsCount"), 10);
    let sql = pragma::literal(&mut e, "SELECT locale FROM android_metadata").unwrap();
    let locale = statement::execute_for_string(&mut e, connection, sql).unwrap();
    assert_eq!(
        &*crate::strings::contents(&e, locale).unwrap(),
        "en_US".encode_utf16().collect::<Vec<_>>()
    );
    close(&mut e, connection).unwrap();
    let list = reference(&e, source, "perConnectionSql");
    crate::java::array_list::append(&mut e, list, path).unwrap();
    let err = open(&mut e, pool, source, 2, true).unwrap_err();
    assert!(
        matches!(err,Error::JavaLinkingUnavailable(ref s) if s=="SQLiteConnection.executePerConnectionSqlFromConfiguration"),
        "{err:?}"
    );
    for (&id, obj) in &e.java_instances.values {
        if obj.class == OWNER {
            assert_eq!(field(&e, id, "mConnectionPtr"), Value::Long(0));
        }
    }
    let mut args = parameters(&mut e, source, path).unwrap();
    args.enable_trace = true;
    assert!(
        matches!(native_open(&mut e,&args),Err(Error::JavaLinkingUnavailable(s)) if s.contains("trace/profile"))
    );
}

#[test]
fn both_custom_function_maps_block_publication_in_registration_order() {
    let (mut e, _, id, _) = paused(4);
    let config = reference(&e, id, "mConfiguration");
    check_custom_configuration(&e, config).unwrap();
    let key = e.new_string("f").unwrap();
    for (name, method) in [
        (
            "customAggregateFunctions",
            "nativeRegisterCustomAggregateFunction",
        ),
        (
            "customScalarFunctions",
            "nativeRegisterCustomScalarFunction",
        ),
    ] {
        let map = reference(&e, config, name);
        crate::java::bootstrap::array_map::first_string_entry(&mut e, map, key, key).unwrap();
        assert!(
            matches!(check_custom_configuration(&e,config),Err(Error::JavaLinkingUnavailable(s)) if s==format!("SQLiteConnection.{method}"))
        );
    }
}
