//! Android 16 SQLiteConnectionPool.java:213–239, SQLiteDatabase.java:1168–1197.
use super::{
    assign, build, configure_test, construct, database, monitor, Engine, Error, Value, BUILDER,
    DATABASE,
};
use crate::java::{
    arrays,
    bootstrap::{concurrent_map::tests::fixture, sqlite_connection::statement},
};

const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";
const CONNECTION: &str = "Landroid/database/sqlite/SQLiteConnection;";
const OBJECT: &str = "Ljava/lang/Object;";

fn setup() -> (Engine, u64) {
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    configure_test(&mut e);
    let builder = construct(&mut e, &[BUILDER], |e, id, owner| {
        for key in ["mLookasideSlotCount", "mLookasideSlotSize"] {
            assign(e, id, owner, key, "I", Value::Int(-1))?;
        }
        assign(e, id, owner, "mOpenFlags", "I", Value::Int(16))
    })
    .unwrap();
    let params = build(&mut e, builder).unwrap();
    (e, params)
}

fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Value {
    let obj = &e.java_instances.values[&id];
    obj.fields[&(obj.class.clone(), name.into(), ty.into())].clone()
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let Value::Reference(result) = field(e, id, name, ty) else {
        panic!()
    };
    result
}

fn registry(e: &Engine) -> u64 {
    let Value::Reference(map) = e.java_methods.classes[DATABASE].fields
        [&("sActiveDatabases".into(), "Ljava/util/WeakHashMap;".into())]
    else {
        panic!()
    };
    assert!(monitor::unlocked(e, map).unwrap());
    map
}

fn closer(e: &Engine, id: u64, name: &str) -> u64 {
    let guard = reference(e, id, name, "Ldalvik/system/CloseGuard;");
    reference(e, guard, "closerNameOrAllocationInfo", OBJECT)
}

#[test]
fn unavailable_native_open_leaves_database_unpublished() {
    let (mut e, params) = setup();
    let result = database(&mut e, None, params);
    assert!(
        matches!(&result,Err(Error::JavaLinkingUnavailable(s)) if s=="SQLiteConnection.nativeOpen"),
        "{result:?}"
    );
    let db = *e
        .java_instances
        .values
        .iter()
        .find(|(_, obj)| obj.class == DATABASE)
        .unwrap()
        .0;
    assert_eq!(reference(&e, db, "mConnectionPoolLocked", POOL), 0);
    assert_eq!(closer(&e, db, "mCloseGuardLocked"), 0);
    assert!(monitor::unlocked(&e, reference(&e, db, "mLock", OBJECT)).unwrap());
    assert_eq!(field(&e, registry(&e), "size", "I"), Value::Int(0));
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn guest_primary_publishes_pool_guards_and_active_database() {
    use sha2::{Digest, Sha256};
    let (mut e, params) = setup();
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let db = database(&mut e, None, params).unwrap();
    let pool = reference(&e, db, "mConnectionPoolLocked", POOL);
    let primary = reference(&e, pool, "mAvailablePrimaryConnection", CONNECTION);
    assert_eq!(field(&e, pool, "mIsOpen", "Z"), Value::Boolean(true));
    assert_eq!(field(&e, pool, "mNextConnectionId", "I"), Value::Int(1));
    assert_eq!(reference(&e, primary, "mPool", POOL), pool);
    assert_eq!(field(&e, primary, "mConnectionId", "I"), Value::Int(0));
    assert_eq!(
        field(&e, primary, "mIsPrimaryConnection", "Z"),
        Value::Boolean(true)
    );
    for (id, key, name) in [
        (db, "mCloseGuardLocked", "close"),
        (pool, "mCloseGuard", "SQLiteConnectionPool.close"),
        (primary, "mCloseGuard", "SQLiteConnection.close"),
    ] {
        let trace = closer(&e, id, key);
        let label = crate::java::constructors::throwable::message(&mut e, trace).unwrap();
        let name = format!("Explicit termination method '{name}' not called");
        assert!(crate::strings::contents(&e, label)
            .unwrap()
            .iter()
            .copied()
            .eq(name.encode_utf16()));
    }
    for id in [db, pool] {
        assert!(monitor::unlocked(&e, reference(&e, id, "mLock", OBJECT)).unwrap());
    }
    let map = registry(&e);
    assert_eq!(field(&e, map, "size", "I"), Value::Int(1));
    let table = reference(&e, map, "table", "[Ljava/util/WeakHashMap$Entry;");
    let entry = (0..arrays::length(&e, table).unwrap())
        .map(|i| arrays::get_reference(&e, table, i as i32).unwrap())
        .find(|id| *id != 0)
        .unwrap();
    assert_eq!(reference(&e, entry, "value", OBJECT), 0);
    assert_eq!(
        e.java_instances.values[&entry].fields[&(
            "java/lang/ref/Reference".into(),
            "referent".into(),
            OBJECT.into()
        )],
        Value::Reference(db)
    );
    let sql = e.new_string("PRAGMA user_version").unwrap();
    assert_eq!(
        statement::execute_for_long(&mut e, primary, sql).unwrap(),
        0
    );
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn version_statements_balance_references_and_preserve_all_signed_bits() {
    use crate::java::bootstrap::sqlite_database::{close, version, CLOSABLE};
    use sha2::{Digest, Sha256};
    let (mut e, params) = setup();
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let db = database(&mut e, None, params).unwrap();
    assert_eq!(version::get(&mut e, db).unwrap(), 0);
    let count = (CLOSABLE.into(), "mReferenceCount".into(), "I".into());
    for v in [5, -7, i32::MAX, i32::MIN] {
        version::set(&mut e, db, v).unwrap();
        assert_eq!(version::get(&mut e, db).unwrap(), v);
        assert_eq!(e.java_instances.values[&db].fields[&count], Value::Int(1));
    }
    let statements = e
        .java_instances
        .values
        .values()
        .filter(|o| o.class == "android/database/sqlite/SQLiteStatement")
        .collect::<Vec<_>>();
    assert_eq!(statements.len(), 9);
    assert!(statements.iter().all(|o| o.fields[&count] == Value::Int(0)));
    close(&mut e, db).unwrap();
    assert!(matches!(
        version::get(&mut e, db),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert_eq!(e.java_instances.values[&db].fields[&count], Value::Int(0));
}
