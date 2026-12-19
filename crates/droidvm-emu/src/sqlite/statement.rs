mod row;
use super::{heap, Engine, Error};
pub(crate) use row::Column;

#[derive(Debug)]
pub(crate) struct Statement {
    pub(crate) ptr: u64,
    pub(crate) params: i32,
    pub(crate) read_only: bool,
    pub(crate) columns: i32,
}

// Keep in sync with tests/sqlite/statement.c.
#[repr(u64)]
#[derive(Clone, Copy, Debug)]
enum Action {
    Prepare,
    Finalize,
    Reset,
    Execute,
    Pragma,
    Long,
    String,
    BindFirstText,
    ColumnName,
    Changes,
    ColumnCount,
    Step,
    Column,
    ResetCursor,
    BindNull,
    BindText,
    BindLong,
    BindDouble,
    BindBlob,
}

impl Engine {
    fn statement_call(
        &mut self,
        db: u64,
        action: Action,
        ptr: u64,
        sql: &[u16],
    ) -> Result<[u64; 3], Error> {
        self.statement_call_index(db, action, ptr, sql, 0)
    }

    fn statement_call_index(
        &mut self,
        db: u64,
        action: Action,
        ptr: u64,
        sql: &[u16],
        index: i32,
    ) -> Result<[u64; 3], Error> {
        self.statement_input(db, action, ptr, sql, &[], index)
    }

    fn statement_input(
        &mut self,
        db: u64,
        action: Action,
        ptr: u64,
        sql: &[u16],
        raw: &[u8],
        index: i32,
    ) -> Result<[u64; 3], Error> {
        let api = self
            .sqlite
            .ok_or_else(|| Error::Elf("missing guest SQLite library".into()))?;
        self.require_idle_execution()?;
        if sql.len() > crate::strings::MAX_UNITS {
            return Err(Error::InvalidJavaObject("SQLite statement too long".into()));
        }
        if raw.len() > i32::MAX as usize {
            return Err(Error::InvalidJavaObject("SQLite argument too long".into()));
        }
        let bytes = (sql.len() * 2 + raw.len()) as u64;
        let out = heap::allocate(self, 26 + bytes)?
            .ok_or_else(|| Error::Elf("SQLite statement allocation failed".into()))?;
        let result = (|| {
            self.write(out, &[0; 24])?;
            if matches!(
                action,
                Action::Prepare | Action::BindFirstText | Action::BindText
            ) {
                let buf: Vec<_> = sql
                    .iter()
                    .copied()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect();
                self.write(out + 24, &buf)?;
            } else if !raw.is_empty() {
                self.write(out + 24, raw)?;
            }
            let rc = self.sqlite_call(
                api.statement,
                &[
                    db,
                    action as u64,
                    ptr,
                    out,
                    out + 24,
                    bytes,
                    u64::from(index as u32),
                ],
            )?;
            if rc != 0 {
                return Err(self.statement_error(out, action, rc, sql)?);
            }
            Ok([
                self.read_u64(out)?,
                self.read_u64(out + 8)?,
                self.read_u64(out + 16)?,
            ])
        })();
        heap::release(self, out)?;
        result
    }

    // Android 16 android_database_SQLiteConnection.cpp:407–421,586–599.
    fn statement_error(
        &mut self,
        out: u64,
        action: Action,
        rc: i32,
        sql: &[u16],
    ) -> Result<Error, Error> {
        const ROW: i32 = 100;
        const DONE: i32 = 101;
        let object = if rc == ROW {
            crate::java::sqlite_exception(
                self,
                0,
                "unknown error",
                Some(
                    "Queries can be performed using SQLiteDatabase query or rawQuery methods only.",
                ),
            )?
        } else if rc == DONE {
            crate::java::sqlite_exception(self, DONE, "", None)?
        } else {
            let code = self.read_u64(out)? as i32;
            let addr = self.read_u64(out + 8)?;
            let size = self.read_u64(out + 16)?;
            if code == 0 || addr == 0 || size > crate::strings::MAX_UNITS as u64 {
                return Ok(Error::JavaLinkingUnavailable(format!(
                    "SQLite {action:?} returned {rc}"
                )));
            }
            let message = String::from_utf8(self.read(addr, size as usize)?)
                .map_err(|_| Error::InvalidJavaString("SQLite diagnostic".into()))?;
            if message.starts_with("unsupported guest ") {
                return Ok(Error::JavaLinkingUnavailable(message));
            }
            let context = if matches!(action, Action::Step) && matches!(rc, 5 | 6) {
                Some("retrycount exceeded".into())
            } else if matches!(action, Action::Prepare) {
                let query = String::from_utf16(sql)
                    .map_err(|_| Error::InvalidJavaString("SQLite query".into()))?;
                Some(format!(", while compiling: {query}"))
            } else {
                None
            };
            crate::java::sqlite_exception(self, code, &message, context.as_deref())?
        };
        Ok(Error::UncaughtJavaException { object })
    }

    pub(crate) fn sqlite_prepare(&mut self, db: u64, sql: &[u16]) -> Result<Statement, Error> {
        let [ptr, info, columns] = self.statement_call(db, Action::Prepare, 0, sql)?;
        if ptr == 0 {
            return Err(Error::Elf("SQLite prepare returned no handle".into()));
        }
        let statement = Statement {
            ptr,
            params: info as i32,
            read_only: info >> 32 != 0,
            columns: columns as i32,
        };
        if statement.params < 0
            || statement.columns < 0
            || columns > i32::MAX as u64
            || info >> 32 > 1
        {
            self.sqlite_finalize(db, ptr)?;
            return Err(Error::Elf("invalid SQLite statement metadata".into()));
        }
        Ok(statement)
    }
    pub(crate) fn sqlite_finalize(&mut self, db: u64, ptr: u64) -> Result<(), Error> {
        self.statement_call(db, Action::Finalize, ptr, &[])
            .map(drop)
    }
    pub(crate) fn sqlite_reset(&mut self, db: u64, ptr: u64) -> Result<(), Error> {
        self.statement_call(db, Action::Reset, ptr, &[]).map(drop)
    }
    // Android 16 android_database_SQLiteConnection.cpp:543–556.
    // The current Java caller binds exactly one string at index 1.
    pub(crate) fn sqlite_bind_first_text(
        &mut self,
        db: u64,
        ptr: u64,
        text: &[u16],
    ) -> Result<(), Error> {
        self.statement_call(db, Action::BindFirstText, ptr, text)
            .map(drop)
    }

    // Android 16 android_database_SQLiteConnection.cpp:511–519,543–556.
    // A non-null empty UTF-16 string is distinct from an SQL NULL.
    pub(crate) fn sqlite_bind_text(
        &mut self,
        db: u64,
        ptr: u64,
        index: i32,
        value: Option<&[u16]>,
    ) -> Result<(), Error> {
        let (action, text) = match value {
            Some(text) => (Action::BindText, text),
            None => (Action::BindNull, &[][..]),
        };
        self.statement_call_index(db, action, ptr, text, index)
            .map(drop)
    }

    // Android 16 android_database_SQLiteConnection.cpp:521–542,558–570.
    pub(crate) fn sqlite_bind_long(
        &mut self,
        db: u64,
        ptr: u64,
        index: i32,
        value: i64,
    ) -> Result<(), Error> {
        self.statement_input(db, Action::BindLong, ptr, &[], &value.to_le_bytes(), index)
            .map(drop)
    }
    pub(crate) fn sqlite_bind_double(
        &mut self,
        db: u64,
        ptr: u64,
        index: i32,
        value: f64,
    ) -> Result<(), Error> {
        self.statement_input(
            db,
            Action::BindDouble,
            ptr,
            &[],
            &value.to_le_bytes(),
            index,
        )
        .map(drop)
    }
    pub(crate) fn sqlite_bind_blob(
        &mut self,
        db: u64,
        ptr: u64,
        index: i32,
        value: &[u8],
    ) -> Result<(), Error> {
        self.statement_input(db, Action::BindBlob, ptr, &[], value, index)
            .map(drop)
    }
    pub(crate) fn sqlite_execute(
        &mut self,
        db: u64,
        ptr: u64,
        allow_rows: bool,
    ) -> Result<(), Error> {
        let action = if allow_rows {
            Action::Pragma
        } else {
            Action::Execute
        };
        self.statement_call(db, action, ptr, &[]).map(drop)
    }
    pub(crate) fn sqlite_long(&mut self, db: u64, ptr: u64) -> Result<i64, Error> {
        Ok(self.statement_call(db, Action::Long, ptr, &[])?[0] as i64)
    }
    pub(crate) fn sqlite_string(&mut self, db: u64, ptr: u64) -> Result<Option<Vec<u16>>, Error> {
        let [addr, bytes, _] = self.statement_call(db, Action::String, ptr, &[])?;
        self.sqlite_text(addr, bytes)
    }

    pub(crate) fn sqlite_column_count(&mut self, db: u64, ptr: u64) -> Result<i32, Error> {
        Ok(self.statement_call(db, Action::ColumnCount, ptr, &[])?[0] as i32)
    }

    pub(crate) fn sqlite_changed_rows(&mut self, db: u64, ptr: u64) -> Result<i32, Error> {
        Ok(self.statement_call(db, Action::Changes, ptr, &[])?[0] as i32)
    }

    pub(crate) fn sqlite_column_name(
        &mut self,
        db: u64,
        ptr: u64,
        index: i32,
    ) -> Result<Vec<u16>, Error> {
        let [addr, bytes, _] =
            self.statement_call_index(db, Action::ColumnName, ptr, &[], index)?;
        self.sqlite_text(addr, bytes)?
            .ok_or_else(|| Error::Elf("missing SQLite column name".into()))
    }

    fn sqlite_text(&self, addr: u64, bytes: u64) -> Result<Option<Vec<u16>>, Error> {
        if addr == 0 {
            return Ok(None);
        }
        if bytes % 2 != 0 || bytes > 2 * crate::strings::MAX_UNITS as u64 {
            return Err(Error::InvalidJavaObject(
                "invalid SQLite text length".into(),
            ));
        }
        let data = self.read(addr, bytes as usize)?;
        Ok(Some(
            data.chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn statement_round_trip() {
        use sha2::{Digest, Sha256};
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
        let prepare = |e: &mut Engine, s: &str| {
            e.sqlite_prepare(db, &s.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        };
        let bound = prepare(&mut e, "SELECT ?");
        for text in ["", "fr_CA", "a\0汉😀"] {
            let units = text.encode_utf16().collect::<Vec<_>>();
            e.sqlite_bind_first_text(db, bound.ptr, &units).unwrap();
            assert_eq!(e.sqlite_string(db, bound.ptr).unwrap(), Some(units));
            e.sqlite_reset(db, bound.ptr).unwrap();
            assert_eq!(e.sqlite_string(db, bound.ptr).unwrap(), None);
            e.sqlite_reset(db, bound.ptr).unwrap();
        }
        e.sqlite_finalize(db, bound.ptr).unwrap();
        let meta = prepare(&mut e, "SELECT ?2, ?1, :abc");
        assert_eq!((meta.params, meta.read_only, meta.columns), (3, true, 3));
        e.sqlite_finalize(db, meta.ptr).unwrap();
        assert!(e.sqlite_reset(db, meta.ptr).is_err());
        for sql in [
            "CREATE TABLE t(x)",
            "INSERT INTO t VALUES(-9223372036854775808)",
            "BEGIN",
            "DELETE FROM t",
            "ROLLBACK",
        ] {
            let stmt = prepare(&mut e, sql);
            assert_eq!(stmt.columns, 0);
            e.sqlite_execute(db, stmt.ptr, false).unwrap();
            e.sqlite_finalize(db, stmt.ptr).unwrap();
        }
        let stmt = prepare(&mut e, "SELECT x FROM t");
        for _ in 0..2 {
            assert_eq!(e.sqlite_long(db, stmt.ptr).unwrap(), i64::MIN);
            e.sqlite_reset(db, stmt.ptr).unwrap();
        }
        e.sqlite_finalize(db, stmt.ptr).unwrap();
        let stmt = prepare(
            &mut e,
            "SELECT '中文🎵'||char(0)||'x' UNION ALL SELECT NULL UNION ALL SELECT ''",
        );
        let value = e.sqlite_string(db, stmt.ptr).unwrap().unwrap();
        assert_eq!(String::from_utf16(&value).unwrap(), "中文🎵\0x");
        assert_eq!(e.sqlite_string(db, stmt.ptr).unwrap(), None);
        assert_eq!(e.sqlite_string(db, stmt.ptr).unwrap(), Some(vec![]));
        e.sqlite_finalize(db, stmt.ptr).unwrap();
        let stmt = prepare(&mut e, "PRAGMA journal_mode");
        assert!(e.sqlite_execute(db, stmt.ptr, false).is_err());
        e.sqlite_reset(db, stmt.ptr).unwrap();
        e.sqlite_execute(db, stmt.ptr, true).unwrap();
        e.sqlite_finalize(db, stmt.ptr).unwrap();
        let stmt = prepare(&mut e, "SELECT x AS '中文🎵', 2 AS '' FROM t");
        assert_eq!(e.sqlite_column_count(db, stmt.ptr).unwrap(), 2);
        let name = e.sqlite_column_name(db, stmt.ptr, 0).unwrap();
        assert_eq!(String::from_utf16(&name).unwrap(), "中文🎵");
        assert_eq!(
            e.sqlite_column_name(db, stmt.ptr, 1).unwrap(),
            Vec::<u16>::new()
        );
        assert!(e.sqlite_column_name(db, stmt.ptr, -1).is_err());
        assert!(e.sqlite_column_name(db, stmt.ptr, 2).is_err());
        assert!(e.sqlite_changed_rows(db, stmt.ptr).is_err());
        e.sqlite_finalize(db, stmt.ptr).unwrap();
        assert!(e.sqlite_bind_first_text(db, stmt.ptr, &[]).is_err());
        for (sql, expected) in [
            ("INSERT INTO t VALUES(1),(2)", 2),
            ("UPDATE t SET x=3 WHERE x>0", 2),
            ("DELETE FROM t WHERE x=9", 0),
            ("DELETE FROM t", 3),
        ] {
            let stmt = prepare(&mut e, sql);
            assert_eq!(e.sqlite_changed_rows(db, stmt.ptr).unwrap(), expected);
            e.sqlite_finalize(db, stmt.ptr).unwrap();
        }
        e.close_sqlite_file(db).unwrap();
    }
}
