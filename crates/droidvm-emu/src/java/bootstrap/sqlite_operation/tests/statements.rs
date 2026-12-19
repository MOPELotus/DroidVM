use super::*;
use crate::java::{constructors::throwable, monitor};
mod transaction;

fn setup(debug: bool) -> (Engine, u64, u64, u64) {
    let mut e = fixture();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[
        "user.language=en".into()
    ]))
    .unwrap();
    e.configure_application_uid(10_000).unwrap();
    e.configure_build_debuggable(debug).unwrap();
    e.configure_android_log("example", Some(2)).unwrap();
    e.configure_database_trace_enabled(false).unwrap();
    let path = e.new_string(":memory:").unwrap();
    let source = e.new_sqlite_configuration(path, 1).unwrap();
    let pool = e.new_sqlite_connection_pool(source).unwrap();
    let conn = construct(&mut e, &[CONNECTION], |e, id, _| {
        assign(
            e,
            id,
            CONNECTION,
            "mPool",
            "Landroid/database/sqlite/SQLiteConnectionPool;",
            Value::Reference(pool),
        )?;
        let log = new_log(e, id)?;
        assign(
            e,
            id,
            CONNECTION,
            "mRecentOperations",
            &format!("L{LOG};"),
            Value::Reference(log),
        )
    })
    .unwrap();
    let log = reference(&e, conn, "mRecentOperations");
    let slots = reference(&e, log, "mOperations");
    (e, conn, log, slots)
}

#[test]
fn slow_statement_results_and_exception_are_scoped_to_the_current_operation() {
    let (mut e, conn, log, slots) = setup(false);
    e.properties
        .test_property("db.log.slow_query_threshold", "0")
        .unwrap();
    let sql = e.new_string("SELECT\t\r\n\n\u{3000}1  +  2").unwrap();
    let value = e.new_string("three").unwrap();
    let first = begin(&mut e, conn, "executeForLong", sql).unwrap();
    set_result_long(&mut e, conn, 3).unwrap();
    end(&mut e, conn, first).unwrap();
    let second = begin(&mut e, conn, "executeForString", sql).unwrap();
    assert_eq!(field(&e, log, "mResultLong"), Value::Long(i64::MIN));
    set_result_string(&mut e, conn, value).unwrap();
    end(&mut e, conn, second).unwrap();
    let third = begin(&mut e, conn, "execute", sql).unwrap();
    assert_eq!(field(&e, log, "mResultString"), Value::Reference(0));
    let ex =
        throwable::construct_native(&mut e, throwable::SQLITE, throwable::Message::Text("busy"))
            .unwrap();
    fail_operation(&mut e, conn, third, ex).unwrap();
    end(&mut e, conn, third).unwrap();
    let op = |index| arrays::get_reference(&e, slots, index).unwrap();
    assert_eq!(reference(&e, op(0), "mSql"), sql);
    assert_eq!(field(&e, op(0), "mResultLong"), Value::Long(3));
    assert_eq!(reference(&e, op(1), "mResultString"), value);
    assert_eq!(reference(&e, op(2), "mException"), ex);
    let expected=[
        b"\x03SQLiteConnection\0executeForLong took 0ms - succeeded, sql=\"SELECT 1  +  2\", path=:memory:, result=3\0".to_vec(),
        b"\x03SQLiteConnection\0executeForString took 0ms - succeeded, sql=\"SELECT 1  +  2\", path=:memory:, result=\"three\"\0".to_vec(),
        b"\x03SQLiteConnection\0execute took 0ms - failed, sql=\"SELECT 1  +  2\", path=:memory:, exception=\"busy\"\0".to_vec()
    ];
    assert_eq!(e.main_log.records(), &expected);
    assert!(monitor::unlocked(&e, slots).unwrap());
}

#[test]
fn overwritten_cookie_cannot_fail_or_end_the_reused_slot() {
    let (mut e, conn, log, slots) = setup(false);
    let sql = e.new_string("SELECT 1").unwrap();
    let ex =
        throwable::construct_native(&mut e, throwable::SQLITE, throwable::Message::Text("busy"))
            .unwrap();
    let stale = begin(&mut e, conn, "execute", sql).unwrap();
    fail_operation(&mut e, conn, stale, ex).unwrap();
    end(&mut e, conn, stale).unwrap();
    let op = arrays::get_reference(&e, slots, 0).unwrap();
    assert_eq!(reference(&e, op, "mException"), ex);
    for i in 1..20 {
        let cookie = begin(&mut e, conn, "execute", sql).unwrap();
        assert_eq!(cookie, (i << 8) | i);
        end(&mut e, conn, cookie).unwrap();
    }
    let current = begin(&mut e, conn, "executeForLong", sql).unwrap();
    assert_eq!(current, 20 << 8);
    assert_eq!(arrays::get_reference(&e, slots, 0).unwrap(), op);
    fail_operation(&mut e, conn, stale, ex).unwrap();
    end(&mut e, conn, stale).unwrap();
    assert_eq!(field(&e, op, "mException"), Value::Reference(0));
    assert_eq!(field(&e, op, "mFinished"), Value::Boolean(false));
    assert_eq!(field(&e, log, "mIndex"), Value::Int(0));
    let count = reference(&e, reference(&e, conn, "mPool"), "mTotalStatementsCount");
    assert_eq!(e.atomic_long_value(count).unwrap(), 20);
    set_result_long(&mut e, conn, 1).unwrap();
    end(&mut e, conn, current).unwrap();
    assert_eq!(e.atomic_long_value(count).unwrap(), 21);
    assert_eq!(field(&e, op, "mResultLong"), Value::Long(i64::MIN));
    assert!(e.main_log.records().is_empty());
    assert!(monitor::unlocked(&e, slots).unwrap());
}

#[test]
fn one_string_argument_is_retained_until_slot_reuse_and_only_logged_in_detailed_mode() {
    use crate::java::array_list;
    for (debug, property) in [(false, "true"), (true, "false"), (true, "true")] {
        let (mut e, conn, _, slots) = setup(debug);
        e.properties
            .test_property("db.log.slow_query_threshold", "0")
            .unwrap();
        e.properties
            .test_property("db.log.detailed", property)
            .unwrap();
        let sql = e.new_string("SELECT ?").unwrap();
        let value = e.new_string("en_US").unwrap();
        let cookie = begin_with_string(&mut e, conn, "execute", sql, value).unwrap();
        end(&mut e, conn, cookie).unwrap();
        let op = arrays::get_reference(&e, slots, 0).unwrap();
        let list = reference(&e, op, "mBindArgs");
        assert_eq!(array_list::contents(&e, list).unwrap(), vec![value]);
        let args = if debug && property == "true" {
            ", bindArgs=[\"en_US\"]"
        } else {
            ""
        };
        let expected=format!("\x03SQLiteConnection\0execute took 0ms - succeeded, sql=\"SELECT ?\"{args}, path=:memory:\0");
        assert_eq!(e.main_log.records(), &[expected.into_bytes()]);
        let plain = e.new_string("SELECT 1").unwrap();
        for _ in 1..=20 {
            let cookie = begin(&mut e, conn, "execute", plain).unwrap();
            end(&mut e, conn, cookie).unwrap();
        }
        assert_eq!(arrays::get_reference(&e, slots, 0).unwrap(), op);
        assert_eq!(reference(&e, op, "mBindArgs"), list);
        assert_eq!(array_list::contents(&e, list).unwrap(), Vec::<u64>::new());
    }
}

#[test]
fn changed_row_detail_is_emitted_once_after_the_operation_finishes() {
    let (mut e, conn, _, slots) = setup(false);
    e.properties
        .test_property("db.log.slow_query_threshold", "0")
        .unwrap();
    let sql = e.new_string("UPDATE t SET n=2").unwrap();
    let cookie = begin(&mut e, conn, "executeForChangedRowCount", sql).unwrap();
    end_changed(&mut e, conn, cookie, 2).unwrap();
    let op = arrays::get_reference(&e, slots, 0).unwrap();
    assert_eq!(field(&e, op, "mFinished"), Value::Boolean(true));
    let expected=b"\x03SQLiteConnection\0executeForChangedRowCount took 0ms - succeeded, sql=\"UPDATE t SET n=2\", path=:memory:, changedRows=2\0";
    assert_eq!(e.main_log.records(), &[expected.to_vec()]);
    assert!(monitor::unlocked(&e, slots).unwrap());
}

#[test]
fn deferred_details_keep_argument_order_and_never_retain_blob_contents() {
    use crate::java::{array_list, boxed};
    let (mut e, conn, _, slots) = setup(true);
    e.properties
        .test_property("db.log.slow_query_threshold", "0")
        .unwrap();
    e.properties
        .test_property("db.log.detailed", "true")
        .unwrap();
    let sql = e.new_string("SELECT ?,?,?,?,?").unwrap();
    let text = e.new_string("甲").unwrap();
    let blob = e.new_byte_array(&[1, 2, 3]).unwrap();
    let int = boxed::new_integer(&mut e, 17).unwrap();
    let long = boxed::new_long(&mut e, -4).unwrap();
    let args = arrays::allocate(&mut e, OP, "[Ljava/lang/Object;", 5).unwrap();
    for (index, value) in [text, 0, blob, int, long].into_iter().enumerate() {
        arrays::put_reference(&mut e, args, index as i32, value).unwrap();
    }
    let cookie = begin_with_args(&mut e, conn, "executeForCursorWindow", sql, args).unwrap();
    arrays::put_reference(&mut e, args, 0, 0).unwrap();
    end_deferred(&mut e, conn, cookie, |_| {
        Ok("filledRows=1".encode_utf16().collect())
    })
    .unwrap();
    let op = arrays::get_reference(&e, slots, 0).unwrap();
    let list = reference(&e, op, "mBindArgs");
    let Value::Reference(empty) =
        e.java_methods.classes[CONNECTION].fields[&("EMPTY_BYTE_ARRAY".into(), "[B".into())]
    else {
        panic!()
    };
    assert_ne!(empty, blob);
    assert_eq!(
        array_list::contents(&e, list).unwrap(),
        vec![text, 0, empty, int, long]
    );
    let expected = concat!(
        "\x03SQLiteConnection\0executeForCursorWindow took 0ms - succeeded, ",
        "sql=\"SELECT ?,?,?,?,?\", bindArgs=[\"甲\", null, <byte[]>, 17, -4], ",
        "path=:memory:, filledRows=1\0"
    );
    assert_eq!(e.main_log.records().back().unwrap(), expected.as_bytes());
}
