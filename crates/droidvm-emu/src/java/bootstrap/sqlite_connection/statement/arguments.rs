//! Android 16 SQLiteConnection.java:1036–1047,1236–1276 and
//! DatabaseUtils.java:420–434. Selection arguments arrive as strings or nulls.
use super::{db, log, objects, ptr, throwable, Engine, Error, PREPARED};
use crate::{
    java::{arrays, assignability},
    strings,
};

#[derive(Clone, Copy)]
pub(super) enum Bindings {
    Empty,
    Text(u64),
    Array(u64),
}
impl Bindings {
    pub(super) fn begin(
        self,
        e: &mut Engine,
        conn: u64,
        kind: &str,
        sql: u64,
    ) -> Result<i32, Error> {
        match self {
            Self::Empty | Self::Array(0) => log::begin(e, conn, kind, sql),
            Self::Text(text) => log::begin_with_string(e, conn, kind, sql, text),
            Self::Array(args) => log::begin_with_args(e, conn, kind, sql, args),
        }
    }
    pub(super) fn bind(self, e: &mut Engine, conn: u64, stmt: u64) -> Result<(), Error> {
        let expected = objects::int(e, stmt, PREPARED, "mNumParameters")?;
        let count = match self {
            Self::Empty | Self::Array(0) => 0,
            Self::Text(_) => 1,
            Self::Array(args) => {
                if !assignability::reference(e, args, "[Ljava/lang/Object;")? {
                    return Err(Error::InvalidJavaObject(
                        "SQLite bind arguments must be an Object[]".into(),
                    ));
                }
                arrays::length(e, args)? as i32
            }
        };
        if expected != count {
            let message = e.new_string(&format!(
                "Expected {expected} bind arguments but {count} were provided."
            ))?;
            return Err(Error::UncaughtJavaException {
                object: throwable::from_reference(e, throwable::SQLITE_BIND, message)?,
            });
        }
        if count == 0 {
            return Ok(());
        }
        let database = db(e, conn)?;
        let handle = ptr(e, stmt)?;
        match self {
            Self::Text(text) => {
                e.sqlite_bind_first_text(database, handle, &strings::contents(e, text)?)
            }
            Self::Array(args) => {
                for i in 0..count {
                    let value = arrays::get_reference(e, args, i)?;
                    let text = if value == 0 {
                        None
                    } else if strings::is_string(e, value) {
                        Some(strings::contents(e, value)?)
                    } else {
                        return Err(Error::JavaLinkingUnavailable(
                            "non-string SQLite selection argument".into(),
                        ));
                    };
                    e.sqlite_bind_text(database, handle, i + 1, text.as_deref())?;
                }
                Ok(())
            }
            Self::Empty => Ok(()),
        }
    }
}
