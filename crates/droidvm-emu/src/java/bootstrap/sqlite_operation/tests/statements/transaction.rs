use super::*;
use std::time::Duration;

#[test]
fn transaction_outcome_does_not_consume_statement_results_or_count_as_sql() {
    let (mut e, conn, log, slots) = setup(false);
    let tx = reference(&e, log, "mTransaction");
    let count = reference(&e, reference(&e, conn, "mPool"), "mTotalStatementsCount");
    e.properties
        .test_property("db.log.slow_query_threshold", "0")
        .unwrap();
    set_result_long(&mut e, conn, 99).unwrap();
    for (index, success) in [(0, true), (1, false)] {
        begin_transaction(&mut e, conn, "EXCLUSIVE").unwrap();
        let op = arrays::get_reference(&e, slots, index).unwrap();
        assert_ne!(tx, op);
        assert_eq!(field(&e, op, "mStartWallTime"), Value::Long(8_000_000));
        for name in [
            "mKind",
            "mSql",
            "mStartTime",
            "mStartWallTime",
            "mCookie",
            "mResultLong",
            "mTraced",
            "mFinished",
        ] {
            assert_eq!(field(&e, tx, name), field(&e, op, name));
        }
        assert_eq!(field(&e, log, "mResultLong"), Value::Long(99));
        end_transaction(&mut e, conn, success).unwrap();
        assert_eq!(field(&e, tx, "mStartWallTime"), Value::Long(-1));
        assert_eq!(field(&e, op, "mStartWallTime"), Value::Long(8_000_000));
        assert_eq!(
            field(&e, op, "mResultLong"),
            Value::Long(i64::from(success))
        );
        assert_eq!(field(&e, op, "mFinished"), Value::Boolean(true));
        assert_eq!(field(&e, op, "mEndTime"), Value::Long(123));
        assert_eq!(e.atomic_long_value(count).unwrap(), 0);
        assert!(e.main_log.records().is_empty());
        assert!(monitor::unlocked(&e, slots).unwrap());
    }
}

#[test]
fn long_transaction_survives_ring_wrap_without_overwriting_a_new_statement() {
    let (mut e, conn, log, slots) = setup(false);
    let pool = reference(&e, conn, "mPool");
    let config = reference(&e, pool, "mConfiguration");
    assign(
        &mut e,
        conn,
        CONNECTION,
        "mConfiguration",
        "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
        Value::Reference(config),
    )
    .unwrap();
    let count = reference(&e, pool, "mTotalStatementsCount");
    begin_transaction(&mut e, conn, "IMMEDIATE").unwrap();
    let tx = reference(&e, log, "mTransaction");
    let sql = e.new_string("SELECT 1").unwrap();
    for _ in 0..20 {
        let cookie = begin(&mut e, conn, "executeForLong", sql).unwrap();
        end(&mut e, conn, cookie).unwrap();
    }
    let replaced = arrays::get_reference(&e, slots, 0).unwrap();
    e.configure_clock(Duration::from_secs(8002), Duration::from_millis(2124))
        .unwrap();
    end_transaction(&mut e, conn, true).unwrap();
    assert_eq!(field(&e, replaced, "mCookie"), Value::Int(20 << 8));
    assert_eq!(reference(&e, replaced, "mSql"), sql);
    assert_eq!(field(&e, replaced, "mResultLong"), Value::Long(i64::MIN));
    assert_eq!(field(&e, tx, "mStartWallTime"), Value::Long(-1));
    assert_eq!(e.atomic_long_value(count).unwrap(), 20);
    assert_eq!(field(&e, log, "mTotalLongOperations"), Value::Int(1));
    let ring = reference(&e, log, "mLongOperations");
    let snapshot = arrays::get_reference(&e, reference(&e, ring, "mBuffer"), 0).unwrap();
    assert_ne!(snapshot, tx);
    assert_eq!(
        field(&e, snapshot, "mStartWallTime"),
        Value::Long(8_000_000)
    );
    assert_eq!(field(&e, snapshot, "mResultLong"), Value::Long(1));
    assert_eq!(field(&e, snapshot, "mCookie"), Value::Int(0));
    assert_eq!(field(&e, snapshot, "mSql"), Value::Reference(0));
    assert_eq!(
        e.main_log.records(),
        &[b"\x04SQLiteConnection\0Long db operation: :memory:\0".to_vec()]
    );
}
