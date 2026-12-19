//! Android 16 `android_database_SQLiteConnection.cpp`:725–806,849–890.
//! The caller owns window capacity, row selection and the eventual reset.
use super::{Action, Engine, Error};

#[derive(Debug, PartialEq)]
pub(crate) enum Column {
    Null,
    Integer(i64),
    Float(f64),
    /// Original UTF-8 bytes excluding the terminator added by the window.
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

impl Engine {
    // android_database_SQLiteConnection.cpp:900–906. Keep bindings and
    // preserve the original step error, which reset returns again.
    pub(crate) fn sqlite_reset_cursor(&mut self, db: u64, ptr: u64) -> Result<(), Error> {
        self.statement_call(db, Action::ResetCursor, ptr, &[])
            .map(drop)
    }

    pub(crate) fn sqlite_step(&mut self, db: u64, ptr: u64) -> Result<bool, Error> {
        match self.statement_call(db, Action::Step, ptr, &[])?[0] {
            100 => Ok(true),
            101 => Ok(false),
            _ => Err(Error::Elf("invalid SQLite step result".into())),
        }
    }

    pub(crate) fn sqlite_column(&mut self, db: u64, ptr: u64, index: i32) -> Result<Column, Error> {
        let [kind, value, size] = self.statement_call_index(db, Action::Column, ptr, &[], index)?;
        match kind {
            1 => Ok(Column::Integer(value as i64)),
            2 => Ok(Column::Float(f64::from_bits(value))),
            3 | 4 => {
                if size > i32::MAX as u64 || value == 0 && (kind == 3 || size != 0) {
                    return Err(Error::Elf("invalid SQLite column payload".into()));
                }
                // Copy before the next conversion, step or reset invalidates
                // SQLite's guest pointer (sqlite3.h:5200–5256).
                let data = self.read(value, size as usize)?;
                Ok(if kind == 3 {
                    Column::Text(data)
                } else {
                    Column::Blob(data)
                })
            }
            5 => Ok(Column::Null),
            _ => Err(Error::Elf("invalid SQLite column type".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn database() -> (Engine, u64) {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/sqlite/libdroidvm_sqlite.so"),
        )
        .unwrap();
        let mut e = Engine::new().unwrap();
        e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
            .unwrap();
        let db = e
            .open_sqlite_file(b":memory:", 0x1000_0000, -1, -1)
            .unwrap()
            .unwrap();
        (e, db)
    }

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn cursor_reads_native_types_only_on_rows_and_preserves_embedded_zeros() {
        let (mut e, db) = database();
        let sql = "SELECT NULL, -9223372036854775808, 1.25, '汉'||char(0)||'🎵' AS '名', x'00ff76'
                 UNION ALL SELECT '', 9223372036854775807, -0.0, x'', CAST(x'80ff' AS TEXT)";
        let ptr = e
            .sqlite_prepare(db, &sql.encode_utf16().collect::<Vec<_>>())
            .unwrap()
            .ptr;
        assert_eq!(e.sqlite_column_count(db, ptr).unwrap(), 5);
        assert_eq!(
            e.sqlite_column_name(db, ptr, 3).unwrap(),
            "名".encode_utf16().collect::<Vec<_>>()
        );
        assert!(e.sqlite_column(db, ptr, 0).is_err());
        assert!(e.sqlite_step(db, ptr).unwrap());
        assert!(e.sqlite_column(db, ptr, -1).is_err());
        assert!(e.sqlite_column(db, ptr, 5).is_err());
        assert_eq!(e.sqlite_column(db, ptr, 0).unwrap(), Column::Null);
        assert_eq!(
            e.sqlite_column(db, ptr, 1).unwrap(),
            Column::Integer(i64::MIN)
        );
        assert_eq!(e.sqlite_column(db, ptr, 2).unwrap(), Column::Float(1.25));
        let text = e.sqlite_column(db, ptr, 3).unwrap();
        let blob = e.sqlite_column(db, ptr, 4).unwrap();
        assert!(e.sqlite_step(db, ptr).unwrap());
        assert_eq!(
            e.sqlite_column(db, ptr, 0).unwrap(),
            Column::Text(Vec::new())
        );
        assert_eq!(
            e.sqlite_column(db, ptr, 1).unwrap(),
            Column::Integer(i64::MAX)
        );
        let Column::Float(zero) = e.sqlite_column(db, ptr, 2).unwrap() else {
            panic!()
        };
        assert_eq!(zero.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(
            e.sqlite_column(db, ptr, 3).unwrap(),
            Column::Blob(Vec::new())
        );
        assert_eq!(
            e.sqlite_column(db, ptr, 4).unwrap(),
            Column::Text(vec![128, 255])
        );
        assert!(!e.sqlite_step(db, ptr).unwrap());
        assert!(e.sqlite_column(db, ptr, 0).is_err());
        e.sqlite_reset(db, ptr).unwrap();
        assert!(e.sqlite_step(db, ptr).unwrap());
        assert_eq!(e.sqlite_column(db, ptr, 3).unwrap(), text);
        e.sqlite_finalize(db, ptr).unwrap();
        assert_eq!(text, Column::Text("汉\0🎵".as_bytes().to_vec()));
        assert_eq!(blob, Column::Blob(vec![0, 255, 118]));
        assert!(e.sqlite_step(db, ptr).is_err());
        assert!(e.sqlite_column(db, ptr, 0).is_err());
        e.close_sqlite_file(db).unwrap();
    }

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn cursor_reset_preserves_bindings_and_discards_the_previous_step_error() {
        let (mut e, db) = database();
        let prepare = |e: &mut Engine, sql: &str| {
            e.sqlite_prepare(db, &sql.encode_utf16().collect::<Vec<_>>())
                .unwrap()
                .ptr
        };
        let query = prepare(&mut e, "SELECT ?");
        e.sqlite_bind_first_text(db, query, &[65]).unwrap();
        for _ in 0..2 {
            assert!(e.sqlite_step(db, query).unwrap());
            assert_eq!(
                e.sqlite_column(db, query, 0).unwrap(),
                Column::Text(vec![65])
            );
            e.sqlite_reset_cursor(db, query).unwrap();
        }
        e.sqlite_finalize(db, query).unwrap();
        let bad = prepare(&mut e, "SELECT abs(-9223372036854775808)");
        assert!(matches!(
            e.sqlite_step(db, bad),
            Err(Error::UncaughtJavaException { .. })
        ));
        e.sqlite_reset_cursor(db, bad).unwrap();
        e.sqlite_finalize(db, bad).unwrap();
        e.close_sqlite_file(db).unwrap();
    }

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn cursor_lock_retry_exhaustion_throws_the_guest_table_locked_exception() {
        let (mut e, db) = database();
        crate::jni::start_main(&mut e).unwrap();
        let prepare = |e: &mut Engine, sql: &str| {
            e.sqlite_prepare(db, &sql.encode_utf16().collect::<Vec<_>>())
                .unwrap()
                .ptr
        };
        let create = prepare(&mut e, "CREATE TABLE t AS SELECT 1");
        e.sqlite_execute(db, create, false).unwrap();
        e.sqlite_finalize(db, create).unwrap();
        let query = prepare(&mut e, "SELECT * FROM t");
        assert!(e.sqlite_step(db, query).unwrap());
        let drop_table = prepare(&mut e, "DROP TABLE t");
        let result = e.sqlite_step(db, drop_table);
        let Err(Error::UncaughtJavaException { object }) = result else {
            panic!("{result:?}")
        };
        e.sqlite_reset_cursor(db, drop_table).unwrap();
        e.sqlite_finalize(db, drop_table).unwrap();
        e.sqlite_finalize(db, query).unwrap();
        e.close_sqlite_file(db).unwrap();
        crate::jni::raise(&mut e, object).unwrap();
        assert_eq!(
            e.pending_exception_class(),
            Some("android/database/sqlite/SQLiteTableLockedException")
        );
    }

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn indexed_arguments_preserve_null_empty_text_and_numbered_parameters() {
        let (mut e, db) = database();
        let stmt = e
            .sqlite_prepare(db, &"SELECT ?3,?1,?2,?3".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        assert_eq!(stmt.params, 3);
        let ptr = stmt.ptr;
        for index in [0, 4] {
            assert!(matches!(
                e.sqlite_bind_text(db, ptr, index, None),
                Err(Error::UncaughtJavaException { .. })
            ));
        }
        let text = "a\0😀";
        e.sqlite_bind_text(db, ptr, 3, Some(&text.encode_utf16().collect::<Vec<_>>()))
            .unwrap();
        e.sqlite_bind_text(db, ptr, 1, Some(&[])).unwrap();
        e.sqlite_bind_text(db, ptr, 2, Some(&[65])).unwrap();
        e.sqlite_bind_text(db, ptr, 2, None).unwrap();
        assert!(e.sqlite_step(db, ptr).unwrap());
        for index in [0, 3] {
            assert_eq!(
                e.sqlite_column(db, ptr, index).unwrap(),
                Column::Text(text.as_bytes().to_vec())
            );
        }
        assert_eq!(e.sqlite_column(db, ptr, 1).unwrap(), Column::Text(vec![]));
        assert_eq!(e.sqlite_column(db, ptr, 2).unwrap(), Column::Null);
        e.sqlite_reset(db, ptr).unwrap();
        assert!(e.sqlite_step(db, ptr).unwrap());
        for index in 0..4 {
            assert_eq!(e.sqlite_column(db, ptr, index).unwrap(), Column::Null);
        }
        e.sqlite_finalize(db, ptr).unwrap();
        e.close_sqlite_file(db).unwrap();
    }
}
