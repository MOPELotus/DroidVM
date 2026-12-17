use super::*;
use crate::java::{
    bootstrap::{
        sqlite_database,
        sqlite_open_helper::{self, open},
    },
    constructors::class_value::construct,
    monitor,
};
use sha2::{Digest, Sha256};

const POOL_OWNER: &str = "android/database/sqlite/SQLiteConnectionPool";
const CONN: &str = "Landroid/database/sqlite/SQLiteConnection;";

fn open_database() -> (Engine, u64) {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    open::configure_test(&mut e);
    e.configure_sqlite_compatibility_wal_flags(None).unwrap();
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
            assign(e, id, owner, "mLookasideSlotSize", "I", Value::Int(-1))?;
            assign(e, id, owner, "mLookasideSlotCount", "I", Value::Int(-1))
        },
    )
    .unwrap();
    let params = sqlite_open_helper::build(&mut e, builder).unwrap();
    let db = open::database(&mut e, None, params).unwrap();
    (e, db)
}
fn active(e: &Engine) -> u64 {
    let Value::Reference(map) =
        e.java_methods.classes[OWNER].fields[&("sActiveDatabases".into(), ACTIVE.into())]
    else {
        panic!()
    };
    map
}
fn count(e: &Engine, db: u64) -> Value {
    member(e, db, CLOSABLE, "mReferenceCount", "I").unwrap()
}
fn closed_by(e: &Engine, id: u64, owner: &str) -> u64 {
    let Value::Reference(trace) = member(e, id, owner, "mClosedBy", THROWABLE).unwrap() else {
        panic!()
    };
    trace
}
#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn last_reference_disposes_pool_and_registry_and_preserves_first_close_trace() {
    let (mut e, db) = open_database();
    let pool = reference(&e, db, "mConnectionPoolLocked", POOL).unwrap();
    let Value::Reference(conn) =
        member(&e, pool, POOL_OWNER, "mAvailablePrimaryConnection", CONN).unwrap()
    else {
        panic!()
    };
    let map = active(&e);
    assert_eq!(weak_map::get(&e, map, "size", "I").unwrap(), Value::Int(1));
    assign(&mut e, db, CLOSABLE, "mReferenceCount", "I", Value::Int(2)).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
    let trace = closed_by(&e, db, CLOSABLE);
    assert_eq!(e.java_instances.values[&trace].class, "java/lang/Exception");
    assert_eq!(count(&e, db), Value::Int(1));
    assert_eq!(
        reference(&e, db, "mConnectionPoolLocked", POOL).unwrap(),
        pool
    );
    sqlite_database::release_reference(&mut e, db).unwrap();
    assert_eq!(count(&e, db), Value::Int(0));
    assert_eq!(reference(&e, db, "mConnectionPoolLocked", POOL).unwrap(), 0);
    assert_eq!(weak_map::get(&e, map, "size", "I").unwrap(), Value::Int(0));
    assert_eq!(
        member(&e, pool, POOL_OWNER, "mIsOpen", "Z").unwrap(),
        Value::Boolean(false)
    );
    assert_eq!(
        member(&e, pool, POOL_OWNER, "mAvailablePrimaryConnection", CONN).unwrap(),
        Value::Reference(0)
    );
    assert_eq!(
        member(
            &e,
            conn,
            "android/database/sqlite/SQLiteConnection",
            "mConnectionPtr",
            "J"
        )
        .unwrap(),
        Value::Long(0)
    );
    let cause = closed_by(&e, pool, POOL_OWNER);
    assert_ne!(cause, 0);
    let Err(Error::UncaughtJavaException { object }) = sqlite_connection_pool::close(&mut e, pool)
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    assert_eq!(
        member(&e, object, "java/lang/Throwable", "cause", THROWABLE).unwrap(),
        Value::Reference(cause)
    );
    sqlite_database::close(&mut e, db).unwrap();
    assert_eq!(count(&e, db), Value::Int(-1));
    assert_eq!(closed_by(&e, db, CLOSABLE), trace);
    for id in [
        db,
        map,
        reference(&e, db, "mLock", "Ljava/lang/Object;").unwrap(),
    ] {
        assert!(monitor::unlocked(&e, id).unwrap());
    }
}
