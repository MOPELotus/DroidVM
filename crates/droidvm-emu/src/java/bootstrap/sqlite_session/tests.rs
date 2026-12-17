use super::*;
use crate::java::{
    bootstrap::{concurrent_map::tests::fixture, sqlite_open_helper as helper},
    instances, monitor, thread_local,
};

const DATABASE: &str = "android/database/sqlite/SQLiteDatabase";
const LOCAL: &str = "Ljava/lang/ThreadLocal;";
const SUPPLIER: &str = "android/database/sqlite/SQLiteDatabase$$VmSessionSupplier";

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
    execute_for_changed_row_count(&mut e, db, write, false).unwrap();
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
