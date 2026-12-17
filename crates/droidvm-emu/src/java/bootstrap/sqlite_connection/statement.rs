//! Android 16 SQLiteConnection.java:1082–1176,1299–1306.
mod lru;
mod objects;
use super::{assign, cache, construct, sql_type, Engine, Error, Value, CACHE, OWNER, POOL};
use crate::java::{assignability, monitor::synchronized};
use objects::{flag, increment, long, mark, obtain, recycle, reference, PREPARED, STRING};
const POOL_OWNER: &str = "android/database/sqlite/SQLiteConnectionPool";

fn cache_id(e: &Engine, conn: u64) -> Result<u64, Error> {
    reference(e, conn, OWNER, "mPreparedStatementCache", CACHE)
}
pub(super) fn guard(e: &Engine, conn: u64) -> Result<u64, Error> {
    reference(e, conn, OWNER, "mCloseGuard", super::GUARD)
}
pub(super) fn db(e: &Engine, conn: u64) -> Result<u64, Error> {
    Ok(long(e, conn, OWNER, "mConnectionPtr")? as u64)
}
fn ptr(e: &Engine, stmt: u64) -> Result<u64, Error> {
    Ok(long(e, stmt, PREPARED, "mStatementPtr")? as u64)
}

// SQLiteConnection.java:1489–1491,1551–1553. Existing entries
// retain their sequence until the next acquire detects the mismatch.
pub(in crate::java::bootstrap) fn set_database_seq_num(
    e: &mut Engine,
    conn: u64,
    number: i64,
) -> Result<(), Error> {
    let id = cache_id(e, conn)?;
    synchronized(e, id, |e| {
        assign(
            e,
            id,
            cache::CACHE,
            "mDatabaseSeqNum",
            "J",
            Value::Long(number),
        )
    })
}

pub(super) fn evict_all(e: &mut Engine, conn: u64) -> Result<(), Error> {
    lru::trim(e, conn, cache_id(e, conn)?, -1)
}

fn acquire(e: &mut Engine, conn: u64, sql: u64) -> Result<u64, Error> {
    let pool = reference(e, conn, OWNER, "mPool", POOL)?;
    increment(e, pool, POOL_OWNER, "mTotalPrepareStatements", 1)?;
    let cache = cache_id(e, conn)?;
    let (stmt, seq) = lru::get(e, cache, sql)?;
    let skip = stmt != 0 && flag(e, stmt, PREPARED, "mInUse")?;
    if stmt != 0 && !skip {
        if long(e, stmt, PREPARED, "mSeqNum")? == seq {
            mark(e, stmt, "mInUse", true)?;
            return Ok(stmt);
        }
        lru::remove(e, conn, cache, sql)?;
    }
    increment(e, pool, POOL_OWNER, "mTotalPrepareStatementCacheMiss", 1)?;
    let (native, seq) = synchronized(e, cache, |e| {
        let seq = lru::save_sequence(e, cache)?;
        let native = e.sqlite_prepare(db(e, conn)?, &crate::strings::contents(e, sql)?)?;
        Ok((native, seq))
    })?;
    let prepared: Result<u64, Error> = (|| {
        let kind = sql_type::extended(e, sql)?;
        let stmt = obtain(e, conn, sql, &native, kind, seq)?;
        if !skip
            && matches!(
                kind,
                sql_type::STATEMENT_SELECT | sql_type::STATEMENT_UPDATE | sql_type::STATEMENT_WITH
            )
        {
            lru::put(e, conn, cache, sql, stmt)?;
        }
        Ok(stmt)
    })();
    if prepared.is_err() {
        e.sqlite_finalize(db(e, conn)?, native.ptr)?;
    }
    let stmt = prepared?;
    mark(e, stmt, "mInUse", true)?;
    Ok(stmt)
}
fn release(e: &mut Engine, conn: u64, stmt: u64) -> Result<(), Error> {
    mark(e, stmt, "mInUse", false)?;
    if !flag(e, stmt, PREPARED, "mInCache")? {
        return finalize(e, conn, stmt);
    }
    match e.sqlite_reset(db(e, conn)?, ptr(e, stmt)?) {
        Err(Error::UncaughtJavaException { object })
            if assignability::reference(
                e,
                object,
                "Landroid/database/sqlite/SQLiteException;",
            )? =>
        {
            let sql = reference(e, stmt, PREPARED, "mSql", STRING)?;
            lru::remove(e, conn, cache_id(e, conn)?, sql)
        }
        result => result,
    }
}
fn finalize(e: &mut Engine, conn: u64, stmt: u64) -> Result<(), Error> {
    e.sqlite_finalize(db(e, conn)?, ptr(e, stmt)?)?;
    recycle(e, conn, stmt)
}
#[cfg(test)]
mod tests;

// Android 16 SQLiteConnection.java:739–766,782–810,827–855. Only null
// or one String argument and a null CancellationSignal are supplied by these callers.
use crate::java::{bootstrap::sqlite_operation as log, constructors::throwable};

fn check(e: &mut Engine, conn: u64, stmt: u64, binding: Option<u64>) -> Result<(), Error> {
    if flag(e, conn, OWNER, "mOnlyAllowReadOnlyOperations")?
        && !flag(e, stmt, PREPARED, "mReadOnly")?
    {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteConnection.nativeUpdatesTempOnly".into(),
        ));
    }
    // SQLiteConnection.java:1236–1276. The arity check precedes any bind.
    let expected = objects::int(e, stmt, PREPARED, "mNumParameters")?;
    let supplied = i32::from(binding.is_some());
    if expected != supplied {
        let message = e.new_string(&format!(
            "Expected {expected} bind arguments but {supplied} were provided."
        ))?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, throwable::SQLITE_BIND, message)?,
        });
    }
    if let Some(value) = binding {
        e.sqlite_bind_first_text(
            db(e, conn)?,
            ptr(e, stmt)?,
            &crate::strings::contents(e, value)?,
        )?;
    }
    // SQLiteConnection.java:1308–1316. In-memory DBs bypass BlockGuard.
    // The guest's default lax policy has no read or write callback effects.
    let config = reference(e, conn, OWNER, "mConfiguration", super::CONFIG)?;
    if !e.sqlite_is_in_memory(config)? {
        flag(e, stmt, PREPARED, "mReadOnly")?;
    }
    Ok(())
}

fn run<T>(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    kind: &str,
    binding: Option<u64>,
    action: impl FnOnce(&mut Engine, u64, u64, bool) -> Result<T, Error>,
) -> Result<T, Error> {
    logged(
        e,
        conn,
        sql,
        kind,
        binding,
        |e, stmt, pragma| {
            check(e, conn, stmt, binding)?;
            action(e, db(e, conn)?, ptr(e, stmt)?, pragma)
        },
        |e, conn, cookie, _| log::end(e, conn, cookie),
    )
}

fn logged<T>(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    kind: &str,
    binding: Option<u64>,
    action: impl FnOnce(&mut Engine, u64, bool) -> Result<T, Error>,
    finish: impl FnOnce(&mut Engine, u64, i32, &Result<T, Error>) -> Result<(), Error>,
) -> Result<T, Error> {
    if sql == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "sql must not be null.")?,
        });
    }
    let cookie = match binding {
        Some(value) => log::begin_with_string(e, conn, kind, sql, value)?,
        None => log::begin(e, conn, kind, sql)?,
    };
    let result = (|| {
        let pragma =
            kind == "execute" && e.sqlite_statement_type(sql)? == sql_type::STATEMENT_PRAGMA;
        let stmt = acquire(e, conn, sql)?;
        let result = action(e, stmt, pragma);
        if matches!(result, Ok(_) | Err(Error::UncaughtJavaException { .. })) {
            release(e, conn, stmt)?;
        }
        result
    })();
    match &result {
        Err(Error::UncaughtJavaException { object }) => {
            if assignability::reference(e, *object, "Ljava/lang/RuntimeException;")? {
                log::fail_operation(e, conn, cookie, *object)?;
            }
        }
        Ok(_) => {}
        Err(_) => return result,
    }
    finish(e, conn, cookie, &result)?;
    result
}

pub(in crate::java::bootstrap) fn execute(
    e: &mut Engine,
    conn: u64,
    sql: u64,
) -> Result<(), Error> {
    run(e, conn, sql, "execute", None, Engine::sqlite_execute)
}
pub(in crate::java::bootstrap) fn execute_with_string(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    value: u64,
) -> Result<(), Error> {
    run(e, conn, sql, "execute", Some(value), Engine::sqlite_execute)
}

pub(in crate::java::bootstrap) fn execute_for_long(
    e: &mut Engine,
    conn: u64,
    sql: u64,
) -> Result<i64, Error> {
    run(e, conn, sql, "executeForLong", None, |e, db, stmt, _| {
        let value = e.sqlite_long(db, stmt)?;
        log::set_result_long(e, conn, value)?;
        Ok(value)
    })
}
pub(in crate::java::bootstrap) fn execute_for_string(
    e: &mut Engine,
    conn: u64,
    sql: u64,
) -> Result<u64, Error> {
    run(e, conn, sql, "executeForString", None, |e, db, stmt, _| {
        let value = match e.sqlite_string(db, stmt)? {
            Some(units) => e.new_utf16_string(&units)?,
            None => 0,
        };
        log::set_result_string(e, conn, value)?;
        Ok(value)
    })
}

// SQLiteConnection.java:690–727. Preparation never binds or checks write permissions.
pub(in crate::java::bootstrap) fn prepare(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    info: u64,
) -> Result<(), Error> {
    use crate::java::arrays;
    const INFO: &str = "android/database/sqlite/SQLiteStatementInfo";
    const NAMES: &str = "[Ljava/lang/String;";
    logged(
        e,
        conn,
        sql,
        "prepare",
        None,
        |e, stmt, _| {
            let params = objects::int(e, stmt, PREPARED, "mNumParameters")?;
            assign(e, info, INFO, "numParameters", "I", Value::Int(params))?;
            let read_only = flag(e, stmt, PREPARED, "mReadOnly")?;
            assign(e, info, INFO, "readOnly", "Z", Value::Boolean(read_only))?;
            let native = db(e, conn)?;
            let prepared = ptr(e, stmt)?;
            let count = e.sqlite_column_count(native, prepared)?;
            let names = if count == 0 {
                let Value::Reference(empty) = e.java_methods.classes[OWNER].fields
                    [&("EMPTY_STRING_ARRAY".into(), NAMES.into())]
                else {
                    return Err(Error::InvalidJavaField("EMPTY_STRING_ARRAY".into()));
                };
                empty
            } else {
                arrays::allocate(e, OWNER, NAMES, count)?
            };
            assign(e, info, INFO, "columnNames", NAMES, Value::Reference(names))?;
            for i in 0..count {
                let units = e.sqlite_column_name(native, prepared, i)?;
                let name = e.new_utf16_string(&units)?;
                arrays::put_reference(e, names, i, name)?;
            }
            Ok(())
        },
        |e, conn, cookie, _| log::end(e, conn, cookie),
    )
}

// SQLiteConnection.java:920–953. The deferred slow log includes changedRows.
pub(in crate::java::bootstrap) fn execute_for_changed_row_count(
    e: &mut Engine,
    conn: u64,
    sql: u64,
) -> Result<i32, Error> {
    logged(
        e,
        conn,
        sql,
        "executeForChangedRowCount",
        None,
        |e, stmt, _| {
            check(e, conn, stmt, None)?;
            e.sqlite_changed_rows(db(e, conn)?, ptr(e, stmt)?)
        },
        |e, conn, cookie, result| {
            log::end_changed(e, conn, cookie, result.as_ref().copied().unwrap_or(0))
        },
    )
}
