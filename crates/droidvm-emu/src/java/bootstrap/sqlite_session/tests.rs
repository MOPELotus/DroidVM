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
