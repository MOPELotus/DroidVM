mod window;
use super::*;
use crate::java::{
    bootstrap::{concurrent_map::tests::fixture, sqlite_open_helper as helper},
    instances, monitor, thread_local,
};

const DATABASE: &str = "android/database/sqlite/SQLiteDatabase";
const LOCAL: &str = "Ljava/lang/ThreadLocal;";
const SUPPLIER: &str = "android/database/sqlite/SQLiteDatabase$$VmSessionSupplier";

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn binds_storage_classes_without_stringifying_numbers_or_binary_buffers() {
    use crate::java::{
        arrays,
        bootstrap::{boolean, cursor_window as window},
        boxed,
    };
    let (mut e, db) = memory_database();
    let sql = e
        .new_string("SELECT ?1,?2,?3,?4,?5,?6, typeof(?6), ?6=1.25")
        .unwrap();
    let name = e.new_string("numbers").unwrap();
    let id = window::new(&mut e, name, 4096).unwrap();
    let request = WindowRequest {
        id,
        start: 0,
        required: 0,
        count_all: true,
    };
    let args = arrays::allocate(&mut e, DATABASE, "[Ljava/lang/Object;", 6).unwrap();
    let double = construct(
        &mut e,
        &["java/lang/Number", "java/lang/Double"],
        |e, id, owner| {
            if owner == "java/lang/Number" {
                return Ok(());
            }
            assign(
                e,
                id,
                owner,
                "value",
                "D",
                Value::DoubleBits(1.25_f64.to_bits()),
            )
        },
    )
    .unwrap();
    let values = [
        boxed::new_long(&mut e, i64::MIN).unwrap(),
        boxed::new_integer(&mut e, -17).unwrap(),
        boolean::value_of(&mut e, true).unwrap(),
        e.new_byte_array(&[0, 255, 1]).unwrap(),
        e.new_byte_array(&[]).unwrap(),
        double,
    ];
    for (index, value) in values.into_iter().enumerate() {
        arrays::put_reference(&mut e, args, index as i32, value).unwrap();
    }
    assert_eq!(
        execute_for_cursor_window(&mut e, db, sql, args, true, request).unwrap(),
        1
    );
    for (col, n) in [(0, i64::MIN), (1, -17), (2, 1), (7, 1)] {
        assert_eq!(window::get_type(&mut e, id, 0, col).unwrap(), 1);
        assert_eq!(window::get_long(&mut e, id, 0, col).unwrap(), n);
    }
    for (col, expected) in [(3, &[0, 255, 1][..]), (4, &[][..])] {
        assert_eq!(window::get_type(&mut e, id, 0, col).unwrap(), 4);
        let value = window::get_blob(&mut e, id, 0, col).unwrap();
        assert_eq!(arrays::primitive_bytes(&e, value).unwrap(), expected);
    }
    assert_eq!(window::get_type(&mut e, id, 0, 5).unwrap(), 2);
    let kind = window::get_string(&mut e, id, 0, 6).unwrap();
    assert!(crate::strings::contents(&e, kind)
        .unwrap()
        .iter()
        .copied()
        .eq("real".encode_utf16()));
    window::close(&mut e, id).unwrap();
    super::super::sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn selection_arguments_rebind_cached_window_queries_after_an_arity_error() {
    use crate::java::{arrays, bootstrap::cursor_window as window, constructors::throwable};
    let (mut e, db) = memory_database();
    let sql = e.new_string("SELECT ?3,?2,?1,?3").unwrap();
    let id = window::new(&mut e, 0, 4096).unwrap();
    let request = WindowRequest {
        id,
        start: 0,
        required: 0,
        count_all: true,
    };
    for actual in [0, 1, 4] {
        let args = if actual == 0 {
            0
        } else {
            arrays::allocate(&mut e, DATABASE, "[Ljava/lang/Object;", actual).unwrap()
        };
        let err = execute_for_cursor_window(&mut e, db, sql, args, true, request).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::SQLITE_BIND
        );
        let msg = throwable::message(&mut e, object).unwrap();
        assert!(crate::strings::contents(&e, msg)
            .unwrap()
            .iter()
            .copied()
            .eq(format!("Expected 3 bind arguments but {actual} were provided.").encode_utf16()));
    }
    let args = arrays::allocate(&mut e, DATABASE, "[Ljava/lang/Object;", 3).unwrap();
    let empty = e.new_string("").unwrap();
    arrays::put_reference(&mut e, args, 0, empty).unwrap();
    for s in ["x\0汉😀", "next"] {
        let text = e.new_string(s).unwrap();
        arrays::put_reference(&mut e, args, 2, text).unwrap();
        assert_eq!(
            execute_for_cursor_window(&mut e, db, sql, args, true, request).unwrap(),
            1
        );
        assert_eq!(window::num_rows(&mut e, id).unwrap(), 1);
        assert_eq!(window::get_string(&mut e, id, 0, 1).unwrap(), 0);
        assert_eq!(window::get_type(&mut e, id, 0, 2).unwrap(), 3);
        for col in [0, 3] {
            let v = window::get_string(&mut e, id, 0, col).unwrap();
            assert!(crate::strings::contents(&e, v)
                .unwrap()
                .iter()
                .copied()
                .eq(s.encode_utf16()));
        }
    }
    window::close(&mut e, id).unwrap();
    super::super::sqlite_database::close(&mut e, db).unwrap();
}

#[test]
fn supplied_session_is_lazy_reused_and_recreated_after_removal() {
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    helper::open::configure_test(&mut e);
    let db =
        instances::allocate(&mut e, DATABASE, "Landroid/database/sqlite/SQLiteDatabase;").unwrap();
    let lock = super::super::new_default(&mut e, DATABASE, OBJECT).unwrap();
    assign(
        &mut e,
        db,
        DATABASE,
        "mLock",
        OBJECT,
        Value::Reference(lock),
    )
    .unwrap();
    let supplier = construct(&mut e, &[SUPPLIER], |e, id, owner| {
        assign(
            e,
            id,
            owner,
            "database",
            "Landroid/database/sqlite/SQLiteDatabase;",
            Value::Reference(db),
        )
    })
    .unwrap();
    let key = thread_local::with_initial(&mut e, supplier).unwrap();
    assign(
        &mut e,
        db,
        DATABASE,
        "mThreadSession",
        LOCAL,
        Value::Reference(key),
    )
    .unwrap();
    let path = e.new_string(":memory:").unwrap();
    let config = e.new_sqlite_configuration(path, 0).unwrap();
    assign(
        &mut e,
        db,
        DATABASE,
        "mConfigurationLocked",
        "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
        Value::Reference(config),
    )
    .unwrap();
    let Err(Error::UncaughtJavaException { object }) = e.thread_local_get(key) else {
        panic!("closed database")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    assert!(monitor::unlocked(&e, lock).unwrap());
    let pool = e.new_sqlite_connection_pool(config).unwrap();
    assign(
        &mut e,
        db,
        DATABASE,
        "mConnectionPoolLocked",
        POOL,
        Value::Reference(pool),
    )
    .unwrap();
    let session = e.thread_local_get(key).unwrap();
    assert_eq!(
        reference(&e, session, "mConnectionPool", POOL).unwrap(),
        pool
    );
    let q = reference(&e, session, "mOpenDependents", "Ljava/util/ArrayDeque;").unwrap();
    let a = reference(&e, q, "elements", "[Ljava/lang/Object;").unwrap();
    assert_eq!(arrays::length(&e, a).unwrap(), 17);
    assert_eq!(e.thread_local_get(key).unwrap(), session);
    e.thread_local_remove(key).unwrap();
    assert_ne!(e.thread_local_get(key).unwrap(), session);
}
fn memory_database() -> (Engine, u64) {
    use crate::java::bootstrap::{
        concurrent_map::tests::fixture,
        sqlite_open_helper::{build, open},
    };
    use sha2::{Digest, Sha256};
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    open::configure_test(&mut e);
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let builder = construct(
        &mut e,
        &["android/database/sqlite/SQLiteDatabase$OpenParams$Builder"],
        |e, id, owner| {
            for name in ["mLookasideSlotSize", "mLookasideSlotCount"] {
                assign(e, id, owner, name, "I", Value::Int(-1))?;
            }
            assign(e, id, owner, "mIdleConnectionTimeout", "J", Value::Long(-1))
        },
    )
    .unwrap();
    let params = build(&mut e, builder).unwrap();
    let db = open::database(&mut e, None, params).unwrap();
    (e, db)
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn version_queries_reuse_primary_and_nested_calls_borrow_once() {
    let (mut e, db) = memory_database();
    let read = e.new_string("PRAGMA user_version").unwrap();
    let write = e.new_string("PRAGMA user_version=42").unwrap();
    let (session, flags) = session_flags(&mut e, db, false).unwrap();
    assert_eq!(flags, 2);
    let pool = reference(&e, session, "mConnectionPool", POOL).unwrap();
    let map = reference(&e, pool, "mAcquiredConnections", "Ljava/util/WeakHashMap;").unwrap();
    let conn = reference(&e, pool, "mAvailablePrimaryConnection", CONN).unwrap();
    let get = prepare(&mut e, db, read, false).unwrap();
    let names = reference(&e, get, "columnNames", "[Ljava/lang/String;").unwrap();
    let column = arrays::get_reference(&e, names, 0).unwrap();
    assert_eq!(
        &*crate::strings::contents(&e, column).unwrap(),
        "user_version".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(execute_for_long(&mut e, db, read, true).unwrap(), 0);
    assert_eq!(acquire(&mut e, session, flags).unwrap(), conn);
    assert_eq!(
        reference(&e, pool, "mAvailablePrimaryConnection", CONN).unwrap(),
        0
    );
    let set = prepare(&mut e, db, write, false).unwrap();
    let empty = reference(&e, set, "columnNames", "[Ljava/lang/String;").unwrap();
    assert_eq!(arrays::length(&e, empty).unwrap(), 0);
    execute_for_changed_row_count(&mut e, db, write, false, 0).unwrap();
    assert_eq!(execute_for_long(&mut e, db, read, true).unwrap(), 42);
    assert_eq!(count(&e, session).unwrap(), 1);
    assert_eq!(
        super::super::weak_map::get(&e, map, "size", "I").unwrap(),
        Value::Int(1)
    );
    release(&mut e, session, conn).unwrap();
    let bad = e.new_string("SELECT ?").unwrap();
    assert!(matches!(
        execute_for_long(&mut e, db, bad, true),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert_eq!(
        reference(&e, pool, "mAvailablePrimaryConnection", CONN).unwrap(),
        conn
    );
    assert_eq!(count(&e, session).unwrap(), 0);
    assert_eq!(reference(&e, session, "mConnection", CONN).unwrap(), 0);
    assert_eq!(
        super::super::weak_map::get(&e, map, "size", "I").unwrap(),
        Value::Int(0)
    );
    assert!(matches!(
        pool::release(&mut e, pool, conn),
        Err(Error::UncaughtJavaException { .. })
    ));
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn nested_transactions_propagate_rollback_reuse_records_and_release_the_pool() {
    let (mut e, db) = memory_database();
    let (session, _) = session_flags(&mut e, db, false).unwrap();
    let read = e.new_string("PRAGMA user_version").unwrap();
    let tx = "Landroid/database/sqlite/SQLiteSession$Transaction;";
    let get = |e: &Engine, name: &str| reference(e, session, name, tx).unwrap();
    for f in [end_transaction, set_transaction_successful] {
        assert!(matches!(
            f(&mut e, db),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
    let mut first = 0;
    for (value, child, outer, expected) in [
        (7, true, true, 7),
        (11, false, true, 7),
        (13, true, false, 7),
        (15, true, true, 15),
    ] {
        begin_transaction(&mut e, db).unwrap();
        let top = get(&e, "mTransactionStack");
        assert_ne!(top, 0);
        if first == 0 {
            first = top;
        } else {
            assert_eq!(top, first);
        }
        begin_transaction(&mut e, db).unwrap();
        assert_ne!(get(&e, "mTransactionStack"), top);
        let write = e
            .new_string(&format!("PRAGMA user_version={value}"))
            .unwrap();
        execute_for_changed_row_count(&mut e, db, write, false, 0).unwrap();
        assert_eq!(execute_for_long(&mut e, db, read, true).unwrap(), value);
        if child {
            set_transaction_successful(&mut e, db).unwrap();
        }
        end_transaction(&mut e, db).unwrap();
        assert_eq!(get(&e, "mTransactionStack"), top);
        if outer {
            set_transaction_successful(&mut e, db).unwrap();
            for f in [begin_transaction, set_transaction_successful] {
                assert!(matches!(
                    f(&mut e, db),
                    Err(Error::UncaughtJavaException { .. })
                ));
            }
        }
        assert_eq!(count(&e, session).unwrap(), 1);
        end_transaction(&mut e, db).unwrap();
        assert_eq!(get(&e, "mTransactionPool"), first);
        assert_eq!(get(&e, "mTransactionStack"), 0);
        assert_eq!(count(&e, session).unwrap(), 0);
        assert_eq!(execute_for_long(&mut e, db, read, true).unwrap(), expected);
    }
    super::super::sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn closing_while_borrowed_defers_native_close_then_rejects_the_cached_session() {
    use super::super::{sqlite_database, weak_map};
    let (mut e, db) = memory_database();
    let (session, flags) = session_flags(&mut e, db, false).unwrap();
    let pool = reference(&e, session, "mConnectionPool", POOL).unwrap();
    let conn = acquire(&mut e, session, flags).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
    let record=b"\x04SQLiteConnectionPool\0The connection pool for :memory: has been closed but there are still 1 connections in use.  They will be closed as they are released back to the pool.\0";
    assert_eq!(
        e.main_log.records().back().map(Vec::as_slice),
        Some(record.as_slice())
    );
    assert_eq!(
        weak_map::get(&e, pool, "mIsOpen", "Z").unwrap(),
        Value::Boolean(false)
    );
    assert_ne!(
        weak_map::get(&e, conn, "mConnectionPtr", "J").unwrap(),
        Value::Long(0)
    );
    release(&mut e, session, conn).unwrap();
    assert_eq!(
        weak_map::get(&e, conn, "mConnectionPtr", "J").unwrap(),
        Value::Long(0)
    );
    assert_eq!(
        reference(&e, pool, "mAvailablePrimaryConnection", CONN).unwrap(),
        0
    );
    let Err(Error::UncaughtJavaException { object }) = acquire(&mut e, session, flags) else {
        panic!()
    };
    let cause = reference(&e, pool, "mClosedBy", "Ljava/lang/Throwable;").unwrap();
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    assert_eq!(
        e.java_instances.values[&object].fields[&(
            "java/lang/Throwable".into(),
            "cause".into(),
            "Ljava/lang/Throwable;".into()
        )],
        Value::Reference(cause)
    );
    assert_eq!(count(&e, session).unwrap(), 0);
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn peer_sessions_share_the_pool_but_only_the_main_looper_is_interactive() {
    use crate::{
        java::{bootstrap::weak_map, thread_peer_tests::child},
        jni, QueueBuild, RegisterARM64,
    };
    let (mut e, db) = memory_database();
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    e.prepare_main_looper().unwrap();
    let (main, flags) = session_flags(&mut e, db, true).unwrap();
    assert_eq!(flags, 5);
    assert_eq!(session_flags(&mut e, db, false).unwrap(), (main, 6));
    let conn = acquire(&mut e, main, flags).unwrap();
    assert!(is_db_locked_by_current_thread(&mut e, db).unwrap());
    assert!(!in_transaction(&mut e, db).unwrap());
    assert_eq!(
        weak_map::get(&e, conn, "mOnlyAllowReadOnlyOperations", "Z").unwrap(),
        Value::Boolean(true)
    );
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    e.prepare_looper().unwrap();
    let (worker, flags) = session_flags(&mut e, db, false).unwrap();
    assert_ne!(main, worker);
    assert!(!is_db_locked_by_current_thread(&mut e, db).unwrap());
    assert!(!in_transaction(&mut e, db).unwrap());
    assert_eq!(flags, 2);
    assert_eq!(
        reference(&e, main, "mConnectionPool", POOL).unwrap(),
        reference(&e, worker, "mConnectionPool", POOL).unwrap()
    );
    assert!(matches!(
        acquire(&mut e, worker, flags),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(count(&e, worker).unwrap(), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    release(&mut e, main, conn).unwrap();
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(acquire(&mut e, worker, flags).unwrap(), conn);
    assert_eq!(
        weak_map::get(&e, conn, "mOnlyAllowReadOnlyOperations", "Z").unwrap(),
        Value::Boolean(false)
    );
    release(&mut e, worker, conn).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn sql_transaction_commands_share_the_session_stack_and_outer_connection() {
    use crate::java::bootstrap::{sqlite_database, sqlite_statement, weak_map};
    fn sql(e: &mut Engine, db: u64, command: &str, long: bool) -> Result<i64, Error> {
        let text = e.new_string(command)?;
        let id = sqlite_statement::new(e, db, text)?;
        let result = if long {
            sqlite_statement::simple_query_for_long(e, id)
        } else {
            sqlite_statement::execute_update_delete(e, id).map(i64::from)
        };
        sqlite_statement::close(e, id)?;
        result
    }
    let (mut e, db) = memory_database();
    let (session, _) = session_flags(&mut e, db, false).unwrap();
    for command in ["END", "ROLLBACK"] {
        let Err(Error::UncaughtJavaException { object }) = sql(&mut e, db, command, false) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::ILLEGAL_STATE
        );
    }
    for (command, finish, expected) in [
        ("BEGIN DEFERRED", "cOmMiT", 37),
        ("BEGIN", "ROLLBACK", 37),
        ("BEGIN IMMEDIATE", "END", 39),
    ] {
        assert_eq!(sql(&mut e, db, command, true).unwrap(), 0);
        let tx = reference(
            &e,
            session,
            "mTransactionStack",
            "Landroid/database/sqlite/SQLiteSession$Transaction;",
        )
        .unwrap();
        assert_eq!(weak_map::get(&e, tx, "mMode", "I").unwrap(), Value::Int(2));
        assert_eq!(count(&e, session).unwrap(), 1);
        let value = if finish == "cOmMiT" { 37 } else { 39 };
        sql(&mut e, db, &format!("PRAGMA user_version={value}"), false).unwrap();
        assert_eq!(sql(&mut e, db, finish, false).unwrap(), 0);
        assert_eq!(count(&e, session).unwrap(), 0);
        assert_eq!(
            sql(&mut e, db, "PRAGMA user_version", true).unwrap(),
            expected
        );
    }
    begin_transaction(&mut e, db).unwrap();
    sql(&mut e, db, "BEGIN", false).unwrap();
    sql(&mut e, db, "PRAGMA user_version=101", false).unwrap();
    assert_eq!(sql(&mut e, db, "ROLLBACK", true).unwrap(), 0);
    set_transaction_successful(&mut e, db).unwrap();
    assert!(matches!(
        sql(&mut e, db, "COMMIT", false),
        Err(Error::UncaughtJavaException { .. })
    ));
    end_transaction(&mut e, db).unwrap();
    assert_eq!(sql(&mut e, db, "PRAGMA user_version", true).unwrap(), 39);
    sqlite_database::close(&mut e, db).unwrap();
}
