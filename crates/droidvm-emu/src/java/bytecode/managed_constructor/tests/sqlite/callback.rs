use super::*;
use crate::java::{
    bootstrap::{
        sqlite_database::{close, version},
        sqlite_open_helper::{open::configure_test, CALLBACK},
    },
    bytecode::tests::{bootstrap_method_source, ordinary},
    monitor,
};

const DB: &str = "Landroid/database/sqlite/SQLiteDatabase;";

fn setup(throws: &str) -> (Engine, u64) {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    let mut e = engine(Some(false));
    configure_test(&mut e);
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    for name in ["onConfigure", "onCreate", "onOpen"] {
        let mut body = Vec::new();
        if name == "onConfigure" {
            body.extend([0x206f, 0, 0x0010]);
        }
        if throws == name {
            body.extend([0x0112, 0x0127]);
        } else {
            body.push(0x000e);
        }
        let mut callback = ordinary(CALLBACK, 2, 2, &body);
        callback.name = name.into();
        callback.access_flags = 1;
        callback.code.as_mut().unwrap().outgoing = 2;
        Arc::make_mut(&mut class.definition).methods.push(callback);
    }
    class.source = Some(Arc::new(bootstrap_method_source(
        "Landroid/database/sqlite/SQLiteOpenHelper;",
        "onConfigure",
        "V",
        "VL",
    )));
    let id = allocate(&mut e);
    run(&mut e, id, 0, 12, None).unwrap();
    (e, id)
}
fn cached(e: &Engine, id: u64) -> u64 {
    let Value::Reference(db) = field(e, id, OWNER, "mDatabase", DB) else {
        panic!()
    };
    db
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn helper_publishes_only_after_commit_and_reuses_the_writable_database() {
    let (mut e, id) = setup("");
    writable(&mut e, id, false).unwrap();
    let db = cached(&e, id);
    assert_ne!(db, 0);
    assert_eq!(version::get(&mut e, db).unwrap(), 12);
    version::set(&mut e, db, 17).unwrap();
    writable(&mut e, id, true).unwrap();
    assert_eq!(cached(&e, id), db);
    assert_eq!(version::get(&mut e, db).unwrap(), 17);
    close(&mut e, db).unwrap();
    writable(&mut e, id, false).unwrap();
    let reopened = cached(&e, id);
    assert_ne!(reopened, db);
    assert_eq!(version::get(&mut e, reopened).unwrap(), 12);
    close(&mut e, reopened).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn helper_propagates_callback_exceptions_and_releases_unpublished_handles() {
    for throws in ["onConfigure", "onCreate", "onOpen"] {
        let (mut e, id) = setup(throws);
        let error = writable(&mut e, id, false).unwrap_err();
        let Error::UncaughtJavaException { object } = error else {
            panic!("{throws}: {error:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        let db = *e
            .java_instances
            .values
            .iter()
            .find(|(_, v)| v.class == "android/database/sqlite/SQLiteDatabase")
            .unwrap()
            .0;
        assert_eq!(
            field(
                &e,
                db,
                "android/database/sqlite/SQLiteDatabase",
                "mConnectionPoolLocked",
                "Landroid/database/sqlite/SQLiteConnectionPool;"
            ),
            Value::Reference(0)
        );
        assert_eq!(
            field(
                &e,
                db,
                "android/database/sqlite/SQLiteClosable",
                "mReferenceCount",
                "I"
            ),
            Value::Int(0)
        );
        assert!(monitor::unlocked(&e, id).unwrap());
        assert_eq!(
            field(&e, id, OWNER, "mIsInitializing", "Z"),
            Value::Boolean(false)
        );
        assert_eq!(cached(&e, id), 0);
    }
}
