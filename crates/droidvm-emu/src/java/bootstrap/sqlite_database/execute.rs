//! Android 16 SQLiteDatabase.java:2153–2155,2215–2249.
//! Only the overload without a Java bind array is registered.
use super::{acquire_reference, release_reference, Engine, Error, Value};
use crate::java::bootstrap::{
    sqlite_connection::{STATEMENT_ATTACH, STATEMENT_DDL},
    sqlite_connection_pool, sqlite_statement, weak_map,
};

pub(in crate::java) fn exec_sql(e: &mut Engine, db: u64, sql: u64) -> Result<(), Error> {
    acquire_reference(e, db)?;
    let result = execute(e, db, sql);
    release_reference(e, db)?;
    result
}

fn execute(e: &mut Engine, db: u64, sql: u64) -> Result<(), Error> {
    let kind = e.sqlite_statement_type(sql)?;
    if kind == STATEMENT_ATTACH {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteDatabase ATTACH requires disabling WAL and idle timeout".into(),
        ));
    }
    let result = (|| {
        let stmt = sqlite_statement::new(e, db, sql)?;
        let result = sqlite_statement::execute_update_delete(e, stmt);
        sqlite_statement::close(e, stmt)?;
        result.map(drop)
    })();
    if kind == STATEMENT_DDL && matches!(result, Ok(()) | Err(Error::UncaughtJavaException { .. }))
    {
        let Value::Reference(pool) = weak_map::get(
            e,
            db,
            "mConnectionPoolLocked",
            "Landroid/database/sqlite/SQLiteConnectionPool;",
        )?
        else {
            return Err(Error::InvalidJavaField("mConnectionPoolLocked".into()));
        };
        sqlite_connection_pool::schema_changed(e, pool)?;
    }
    result
}
