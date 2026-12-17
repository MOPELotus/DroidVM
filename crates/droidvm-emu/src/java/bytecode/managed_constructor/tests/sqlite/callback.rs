use super::*;

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn helper_dispatches_configure_before_version_query() {
    use crate::java::{
        bootstrap::sqlite_open_helper::{open::configure_test, CALLBACK},
        bytecode::tests::{bootstrap_method_source, ordinary},
        monitor,
    };
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    for throws in [false, true] {
        let mut e = engine(Some(false));
        configure_test(&mut e);
        e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
            .unwrap();
        let class = e.java_methods.classes.get_mut(CHILD).unwrap();
        let mut body = vec![0x206f, 0, 0x0010];
        if throws {
            body.extend([0x0112, 0x0127]);
        } else {
            body.push(0x000e);
        }
        let mut callback = ordinary(CALLBACK, 2, 2, &body);
        callback.name = "onConfigure".into();
        callback.access_flags = 1;
        callback.code.as_mut().unwrap().outgoing = 2;
        Arc::make_mut(&mut class.definition).methods.push(callback);
        class.source = Some(Arc::new(bootstrap_method_source(
            "Landroid/database/sqlite/SQLiteOpenHelper;",
            "onConfigure",
            "V",
            "VL",
        )));
        let id = allocate(&mut e);
        run(&mut e, id, 0, 1, None).unwrap();
        let error = writable(&mut e, id, false).unwrap_err();
        if throws {
            let Error::UncaughtJavaException { object } = error else {
                panic!("{error:?}")
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
        } else {
            assert!(
                matches!(&error,Error::JavaLinkingUnavailable(s) if s=="SQLiteDatabase.getVersion"),
                "{error:?}"
            );
        }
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
        assert_eq!(
            field(
                &e,
                id,
                OWNER,
                "mDatabase",
                "Landroid/database/sqlite/SQLiteDatabase;"
            ),
            Value::Reference(0)
        );
    }
}
