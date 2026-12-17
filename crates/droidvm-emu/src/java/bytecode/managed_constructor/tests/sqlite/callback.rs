mod ddl;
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
mod transaction;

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

// SQLiteOpenHelper.java:408–449. The DEX override seeds an existing version
// via SQLiteDatabase.setVersion. Only an upgrade from 7 to 12 may reach onUpgrade.
fn seeded(old: u16) -> (Engine, u64) {
    use crate::java::bootstrap::sqlite_open_helper::MIGRATE;
    let (mut e, id) = setup("onCreate");
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let methods = &mut Arc::make_mut(&mut class.definition).methods;
    let mut seed = ordinary(CALLBACK, 2, 2, &[0x0013, old, 0x206e, 0, 1, 0x000e]);
    seed.name = "onConfigure".into();
    seed.access_flags = 1;
    seed.code.as_mut().unwrap().outgoing = 2;
    *methods
        .iter_mut()
        .find(|m| m.name == "onConfigure")
        .unwrap() = seed;
    let mut upgrade = ordinary(
        MIGRATE,
        4,
        4,
        &[
            0x0013, 7, 0x2033, 7, 0x0013, 12, 0x3033, 3, 0x000e, 0x0012, 0x0027,
        ],
    );
    upgrade.name = "onUpgrade".into();
    upgrade.access_flags = 1;
    methods.push(upgrade);
    class.source = Some(Arc::new(bootstrap_method_source(
        DB,
        "setVersion",
        "V",
        "VI",
    )));
    (e, id)
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn helper_uses_existing_version_for_upgrade_no_change_and_default_downgrade() {
    use crate::java::{
        bytecode::{execute_static, Returned},
        constructors::throwable,
    };
    let source = bootstrap_method_source(DB, "getVersion", "I", "I");
    let mut read = ordinary(
        "(Landroid/database/sqlite/SQLiteDatabase;)I",
        1,
        1,
        &[0x106e, 0, 0, 0x000a, 0x000f],
    );
    read.code.as_mut().unwrap().outgoing = 1;
    for old in [7, 12] {
        let (mut e, id) = seeded(old);
        writable(&mut e, id, false).unwrap();
        let db = cached(&e, id);
        let result = execute_static(
            "java/lang/Object",
            &read,
            Some(&source),
            &[Register::Reference(db)],
            Some(&mut e),
        )
        .unwrap();
        assert!(matches!(result, Returned::Word(12)));
        close(&mut e, db).unwrap();
    }
    let (mut e, id) = seeded(13);
    let err = writable(&mut e, id, false).unwrap_err();
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.java_instances.values[&object].class, throwable::SQLITE);
    let msg = throwable::message(&mut e, object).unwrap();
    assert!(crate::strings::contents(&e, msg)
        .unwrap()
        .iter()
        .copied()
        .eq("Can't downgrade database from version 13 to 12".encode_utf16()));
    assert_eq!(cached(&e, id), 0);
}
mod persist;
