use super::*;
use crate::java::bootstrap::{cursor_window as window, sqlite_database};
fn rows(
    e: &mut Engine,
    db: u64,
    sql: u64,
    id: u64,
    start: i32,
    required: i32,
    count_all: bool,
) -> Result<i32, Error> {
    execute_for_cursor_window(
        e,
        db,
        sql,
        0,
        true,
        WindowRequest {
            id,
            start,
            required,
            count_all,
        },
    )
}
#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn fill_restarts_on_the_required_page_and_counts_skipped_rows() {
    let (mut e, db) = memory_database();
    let name = e.new_string("page").unwrap();
    let id = window::new(&mut e, name, 32).unwrap();
    let sql = e
        .new_string(concat!(
            "SELECT 0 AS n UNION ALL SELECT 1 UNION ALL SELECT 2 ",
            "UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5"
        ))
        .unwrap();
    for (all, count) in [(false, 5), (true, 6)] {
        assert_eq!(rows(&mut e, db, sql, id, 0, 3, all).unwrap(), count);
        assert_eq!(window::num_rows(&mut e, id).unwrap(), 2);
        assert_eq!(window::start_position(&e, id).unwrap(), 2);
        for n in 2..=3 {
            assert_eq!(window::get_long(&mut e, id, n, 0).unwrap(), i64::from(n));
        }
    }
    assert_eq!(rows(&mut e, db, sql, id, 4, 5, false).unwrap(), 6);
    assert_eq!(window::start_position(&e, id).unwrap(), 4);
    assert_eq!(window::get_long(&mut e, id, 5, 0).unwrap(), 5);
    let empty = e.new_string("SELECT 1 WHERE 0").unwrap();
    assert_eq!(rows(&mut e, db, empty, id, 3, 3, true).unwrap(), 0);
    assert_eq!(window::start_position(&e, id).unwrap(), 3);
    assert_eq!(
        e.main_log.records().back().unwrap(),
        b"\x06SQLiteConnection\0startPos 3 > actual rows 0\0"
    );
    assert_eq!(window::num_rows(&mut e, id).unwrap(), 0);
    window::close(&mut e, id).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn metadata_and_window_retain_sqlite_column_types_and_binary_lengths() {
    let (mut e, db) = memory_database();
    let id = window::new(&mut e, 0, 256).unwrap();
    let sql = e
        .new_string(
            "SELECT null AS a, -9223372036854775808 AS b, 3.75 AS c, '汉😀' AS d, X'00FF00' AS e",
        )
        .unwrap();
    let info = prepare(&mut e, db, sql, true).unwrap();
    let names = reference(&e, info, "columnNames", "[Ljava/lang/String;").unwrap();
    assert_eq!(arrays::length(&e, names).unwrap(), 5);
    assert_eq!(rows(&mut e, db, sql, id, 0, 0, true).unwrap(), 1);
    for i in 0..5 {
        let name = arrays::get_reference(&e, names, i).unwrap();
        assert_eq!(
            crate::strings::contents(&e, name).unwrap().as_ref(),
            [97 + i as u16]
        );
        assert_eq!(window::get_type(&mut e, id, 0, i).unwrap(), i);
    }
    assert_eq!(window::get_long(&mut e, id, 0, 1).unwrap(), i64::MIN);
    assert_eq!(window::get_long(&mut e, id, 0, 2).unwrap(), 3);
    let text = window::get_string(&mut e, id, 0, 3).unwrap();
    assert_eq!(
        crate::strings::contents(&e, text).unwrap().as_ref(),
        "汉😀".encode_utf16().collect::<Vec<_>>()
    );
    let blob = window::get_blob(&mut e, id, 0, 4).unwrap();
    assert_eq!(arrays::primitive_bytes(&e, blob).unwrap(), [0, 255, 0]);
    window::close(&mut e, id).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn oversized_first_row_is_removed_and_the_statement_and_window_remain_reusable() {
    let (mut e, db) = memory_database();
    let id = window::new(&mut e, 0, 64).unwrap();
    let sql = e
        .new_string("SELECT 1, zeroblob(64) UNION ALL SELECT 2, X'AB'")
        .unwrap();
    let Err(Error::UncaughtJavaException { object }) = rows(&mut e, db, sql, id, 0, 0, true) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "android/database/sqlite/SQLiteBlobTooBigException"
    );
    let msg = throwable::message(&mut e, object).unwrap();
    assert_eq!(
        crate::strings::contents(&e, msg).unwrap().as_ref(),
        "Row too big to fit into CursorWindow requiredPos=0, totalRows=2"
            .encode_utf16()
            .collect::<Vec<_>>()
    );
    assert_eq!(window::num_rows(&mut e, id).unwrap(), 0);
    assert_eq!(rows(&mut e, db, sql, id, 1, 1, true).unwrap(), 2);
    assert_eq!(window::get_long(&mut e, id, 1, 0).unwrap(), 2);
    window::close(&mut e, id).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn session_validates_before_filling_and_special_sql_clears_the_java_window() {
    let (mut e, db) = memory_database();
    let id = window::new(&mut e, 0, 128).unwrap();
    let select = e.new_string("SELECT 1 UNION ALL SELECT 2").unwrap();
    for (sql, message) in [
        (0, "sql must not be null."),
        (select, "window must not be null."),
    ] {
        let err = rows(&mut e, db, sql, 0, 0, 0, true).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        let msg = throwable::message(&mut e, object).unwrap();
        assert_eq!(
            crate::strings::contents(&e, msg).unwrap().as_ref(),
            message.encode_utf16().collect::<Vec<_>>()
        );
    }
    for command in ["BEGIN", "ROLLBACK"] {
        let sql = e.new_string(command).unwrap();
        assert_eq!(rows(&mut e, db, select, id, 1, 1, true).unwrap(), 2);
        assert_eq!(window::start_position(&e, id).unwrap(), 1);
        assert_eq!(window::num_rows(&mut e, id).unwrap(), 1);
        assert_eq!(
            execute_for_cursor_window(
                &mut e,
                db,
                sql,
                0,
                false,
                WindowRequest {
                    id,
                    start: 1,
                    required: 1,
                    count_all: true
                }
            )
            .unwrap(),
            0
        );
        assert_eq!(window::start_position(&e, id).unwrap(), 0);
        assert_eq!(window::num_rows(&mut e, id).unwrap(), 0);
    }
    window::close(&mut e, id).unwrap();
    sqlite_database::close(&mut e, db).unwrap();
}
