use super::*;
use crate::java::monitor;

fn count(e: &Engine, stmt: u64) -> i32 {
    let Value::Int(v) = e.java_instances.values[&stmt].fields
        [&(CLOSABLE.into(), "mReferenceCount".into(), "I".into())]
    else {
        panic!()
    };
    v
}

fn closed_database() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let db = construct(
        &mut e,
        &[CLOSABLE, "android/database/sqlite/SQLiteDatabase"],
        |e, id, owner| {
            if owner == CLOSABLE {
                initialize_closable(e, id)?;
            }
            Ok(())
        },
    )
    .unwrap();
    (e, db)
}

#[test]
fn transaction_programs_share_the_empty_array_and_bypass_session_preparation() {
    let (mut e, db) = closed_database();
    let mut previous = None;
    for query in ["BEGIN", "  COMMIT\r\n", "\0ROLLBACK\u{1f}"] {
        let input = e.new_string(query).unwrap();
        let id = new(&mut e, db, input).unwrap();
        let sql = reference(&e, id, "mSql", STRING).unwrap();
        let expected = query.trim_matches(|c: char| c <= ' ');
        assert_eq!(
            strings::contents(&e, sql).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        assert_eq!(input == sql, query == expected);
        assert_eq!(reference(&e, id, "mDatabase", DB).unwrap(), db);
        assert_eq!(reference(&e, id, "mBindArgs", OBJECTS).unwrap(), 0);
        let names = reference(&e, id, "mColumnNames", STRINGS).unwrap();
        assert_eq!(arrays::descriptor(&e, names), Some(STRINGS));
        assert_eq!(arrays::length(&e, names).unwrap(), 0);
        assert_eq!(*previous.get_or_insert(names), names);
        assert_eq!(count(&e, id), 1);
        let failed = with_reference(&mut e, id, |e, db_arg, sql_arg, read| {
            assert_eq!(count(e, id), 2);
            assert_eq!((db_arg, sql_arg, read), (db, sql, false));
            Err::<(), Error>(Error::UncaughtJavaException {
                object: throwable::argument_without_message(e)?,
            })
        });
        assert!(matches!(failed, Err(Error::UncaughtJavaException { .. })));
        assert_eq!(count(&e, id), 1);
        close(&mut e, id).unwrap();
        assert_eq!(count(&e, id), 0);
        let Err(Error::UncaughtJavaException { object }) = simple_query_for_long(&mut e, id) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::ILLEGAL_STATE
        );
        let message = throwable::message(&mut e, object).unwrap();
        let actual = String::from_utf16(&strings::contents(&e, message).unwrap()).unwrap();
        assert_eq!(
            actual,
            format!("attempt to re-open an already-closed object: SQLiteProgram: {expected}")
        );
        close(&mut e, id).unwrap();
        assert_eq!(count(&e, id), -1);
        assert_eq!(count(&e, db), 1);
        assert!(monitor::unlocked(&e, id).unwrap());
    }
}

#[test]
fn trim_preserves_utf16_units_and_rejects_null_before_prepare() {
    let (mut e, db) = closed_database();
    let input = e.new_utf16_string(&[10, 32, 0xd800, 160, 32]).unwrap();
    let sql = trim(&mut e, input).unwrap();
    assert_eq!(strings::contents(&e, sql).unwrap().as_ref(), &[0xd800, 160]);
    let Err(Error::UncaughtJavaException { object }) = new(&mut e, db, 0) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert!(!e
        .java_instances
        .values
        .values()
        .any(|v| v.class == STATEMENT));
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
fn arm64_user_version_is_prepared_and_executed_on_the_guest_database() {
    let (mut e, db) = memory_database();
    let sql = e.new_string(" PRAGMA user_version;\n").unwrap();
    let read = new(&mut e, db, sql).unwrap();
    let names = reference(&e, read, "mColumnNames", STRINGS).unwrap();
    assert_eq!(arrays::length(&e, names).unwrap(), 1);
    let col = arrays::get_reference(&e, names, 0).unwrap();
    assert_eq!(
        String::from_utf16(&strings::contents(&e, col).unwrap()).unwrap(),
        "user_version"
    );
    assert_eq!(
        e.java_instances.values[&read].fields[&(PROGRAM.into(), "mReadOnly".into(), "Z".into())],
        Value::Boolean(true)
    );
    assert_eq!(simple_query_for_long(&mut e, read).unwrap(), 0);
    let sql = e.new_string("PRAGMA user_version = 37").unwrap();
    let write = new(&mut e, db, sql).unwrap();
    assert_eq!(
        e.java_instances.values[&write].fields[&(PROGRAM.into(), "mReadOnly".into(), "Z".into())],
        Value::Boolean(false)
    );
    execute_update_delete(&mut e, write).unwrap();
    assert_eq!(count(&e, write), 1);
    close(&mut e, write).unwrap();
    assert_eq!(simple_query_for_long(&mut e, read).unwrap(), 37);
    assert_eq!(count(&e, read), 1);
    close(&mut e, read).unwrap();
    assert_eq!(count(&e, db), 1);
    crate::java::bootstrap::sqlite_database::close(&mut e, db).unwrap();
}
#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn prepared_parameter_slots_are_cleared_only_at_last_release() {
    let (mut e, db) = memory_database();
    let sql = e.new_string("SELECT ?1, ?2").unwrap();
    let stmt = new(&mut e, db, sql).unwrap();
    let args = reference(&e, stmt, "mBindArgs", OBJECTS).unwrap();
    assert_eq!(arrays::length(&e, args).unwrap(), 2);
    assert_eq!(arrays::get_reference(&e, args, 0).unwrap(), 0);
    arrays::put_reference(&mut e, args, 1, sql).unwrap();
    assert!(matches!(
        simple_query_for_long(&mut e, stmt),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(count(&e, stmt), 1);
    assert_eq!(arrays::get_reference(&e, args, 1).unwrap(), sql);
    close(&mut e, stmt).unwrap();
    assert_eq!(arrays::get_reference(&e, args, 1).unwrap(), 0);
    crate::java::bootstrap::sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn failed_query_logs_actual_sql_without_bound_data_and_releases_the_window() {
    use crate::java::bootstrap::{cursor_window, sqlite_session::WindowRequest};
    let (mut e, db) = memory_database();
    let sql = e.new_string(" SELECT ?1, zeroblob(64) ").unwrap();
    let q = query::new(&mut e, db, sql).unwrap();
    let args = arrays::allocate(&mut e, PROGRAM, STRINGS, 1).unwrap();
    let secret = e.new_string("private value").unwrap();
    arrays::put_reference(&mut e, args, 0, secret).unwrap();
    query::bind(&mut e, q, args).unwrap();
    let id = cursor_window::new(&mut e, 0, 64).unwrap();
    let result = query::fill(
        &mut e,
        q,
        WindowRequest {
            id,
            start: 0,
            required: 0,
            count_all: true,
        },
    );
    assert!(matches!(result, Err(Error::UncaughtJavaException { .. })));
    assert_eq!(count(&e, id), 1);
    assert_eq!(count(&e, q), 1);
    assert_eq!(e.main_log.records().back().unwrap(),
        b"\x06SQLiteQuery\0exception: Row too big to fit into CursorWindow requiredPos=0, totalRows=1; query: SELECT ?1, zeroblob(64)\0");
    cursor_window::close(&mut e, id).unwrap();
    query::close(&mut e, q).unwrap();
    crate::java::bootstrap::sqlite_database::close(&mut e, db).unwrap();
}

#[test]
fn bind_args_copy_a_covariant_array_and_keep_missing_slots_null() {
    let (mut e, _) = closed_database();
    let input = arrays::allocate(&mut e, PROGRAM, STRINGS, 1).unwrap();
    let text = e.new_string("value").unwrap();
    arrays::put_reference(&mut e, input, 0, text).unwrap();
    let args = bind_args(&mut e, input, 2).unwrap();
    assert_ne!(args, input);
    assert_eq!(arrays::descriptor(&e, args), Some(OBJECTS));
    arrays::put_reference(&mut e, input, 0, 0).unwrap();
    assert_eq!(arrays::get_reference(&e, args, 0).unwrap(), text);
    assert_eq!(arrays::get_reference(&e, args, 1).unwrap(), 0);
    let Err(Error::UncaughtJavaException { object }) = bind_args(&mut e, input, 0) else {
        panic!("extra arguments must fail even for a parameterless statement")
    };
    let msg = throwable::message(&mut e, object).unwrap();
    assert_eq!(
        String::from_utf16(&strings::contents(&e, msg).unwrap()).unwrap(),
        "Too many bind arguments.  1 arguments were provided but the statement needs 0 arguments."
    );
}
