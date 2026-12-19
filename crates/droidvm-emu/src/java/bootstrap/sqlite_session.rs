//! Android 16 SQLiteDatabase.java:112–113,623–634,2942–2947.
//! The supplied thread-local value is installed only after createSession returns.
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct, throwable},
    monitor::synchronized,
    values::Value,
};
use crate::{Engine, Error};

const SESSION: &str = "android/database/sqlite/SQLiteSession";
const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";
const DEQUE: &str = "java/util/ArrayDeque";
const OBJECT: &str = "Ljava/lang/Object;";

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match super::weak_map::get(e, id, name, ty)? {
        Value::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn closed(e: &mut Engine, db: u64) -> Result<u64, Error> {
    let config = reference(
        e,
        db,
        "mConfigurationLocked",
        "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
    )?;
    let label = reference(e, config, "label", "Ljava/lang/String;")?;
    let mut message: Vec<_> = "The database '".encode_utf16().collect();
    message.extend_from_slice(&crate::strings::contents(e, label)?);
    message.extend("' is not open.".encode_utf16());
    let text = e.new_utf16_string(&message)?;
    Err(Error::UncaughtJavaException {
        object: throwable::from_reference(e, throwable::ILLEGAL_STATE, text)?,
    })
}

pub(in crate::java) fn create(e: &mut Engine, db: u64) -> Result<u64, Error> {
    let lock = reference(e, db, "mLock", OBJECT)?;
    let pool = synchronized(e, lock, |e| {
        match reference(e, db, "mConnectionPoolLocked", POOL)? {
            0 => closed(e, db),
            p => Ok(p),
        }
    })?;
    // SQLiteSession.java:171–182,239–245. ArrayDeque.java:188–190.
    construct(e, &[SESSION], |e, id, owner| {
        let queue = construct(
            e,
            &["java/util/AbstractCollection", DEQUE],
            |e, queue, owner| {
                if owner == DEQUE {
                    let elements = arrays::allocate(e, owner, "[Ljava/lang/Object;", 17)?;
                    assign(
                        e,
                        queue,
                        owner,
                        "elements",
                        "[Ljava/lang/Object;",
                        Value::Reference(elements),
                    )?;
                }
                Ok(())
            },
        )?;
        assign(
            e,
            id,
            owner,
            "mOpenDependents",
            "Ljava/util/ArrayDeque;",
            Value::Reference(queue),
        )?;
        assign(
            e,
            id,
            owner,
            "mConnectionPool",
            POOL,
            Value::Reference(pool),
        )
    })
}

#[cfg(test)]
mod tests;

mod pool;
mod transaction;
use super::sqlite_connection::statement;
pub(in crate::java) use transaction::{
    begin_transaction, end_transaction, in_transaction, is_db_locked_by_current_thread,
    set_transaction_successful,
};
const CONN: &str = "Landroid/database/sqlite/SQLiteConnection;";

fn count(e: &Engine, session: u64) -> Result<i32, Error> {
    match super::weak_map::get(e, session, "mConnectionUseCount", "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(Error::InvalidJavaField("mConnectionUseCount".into())),
    }
}
fn acquire(e: &mut Engine, id: u64, flags: i32) -> Result<u64, Error> {
    let mut conn = reference(e, id, "mConnection", CONN)?;
    if conn == 0 {
        conn = pool::acquire(e, reference(e, id, "mConnectionPool", POOL)?, flags)?;
        assign(e, id, SESSION, "mConnection", CONN, Value::Reference(conn))?;
        assign(e, id, SESSION, "mConnectionFlags", "I", Value::Int(flags))?;
    }
    assign(
        e,
        id,
        SESSION,
        "mConnectionUseCount",
        "I",
        Value::Int(count(e, id)?.wrapping_add(1)),
    )?;
    Ok(conn)
}
fn release(e: &mut Engine, id: u64, conn: u64) -> Result<(), Error> {
    let n = count(e, id)?.wrapping_sub(1);
    assign(e, id, SESSION, "mConnectionUseCount", "I", Value::Int(n))?;
    if n != 0 {
        return Ok(());
    }
    let result = pool::release(e, reference(e, id, "mConnectionPool", POOL)?, conn);
    assign(e, id, SESSION, "mConnection", CONN, Value::Reference(0))?;
    result
}

// SQLiteDatabase.java:623–656, SQLiteSession.java:613–629,677–693,
// 779–796,903–944. Preparation does not execute transaction commands.
fn session_flags(e: &mut Engine, db: u64, read_only: bool) -> Result<(u64, i32), Error> {
    let key = reference(e, db, "mThreadSession", "Ljava/lang/ThreadLocal;")?;
    let id = e.thread_local_get(key)?;
    let looper = e.my_looper()?;
    let mut flags = if read_only { 1 } else { 2 };
    if looper != 0 && looper == e.main_looper()? {
        flags |= 4;
    }
    Ok((id, flags))
}
fn run<T>(
    e: &mut Engine,
    db: u64,
    sql: u64,
    read_only: bool,
    special_result: Option<T>,
    action: impl FnOnce(&mut Engine, u64, u64) -> Result<T, Error>,
) -> Result<T, Error> {
    let (session, flags) = session_flags(e, db, read_only)?;
    if sql == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "sql must not be null.")?,
        });
    }
    if let Some(value) = special_result {
        if transaction::execute_special(e, session, flags, sql)? {
            return Ok(value);
        }
    }
    let conn = acquire(e, session, flags)?;
    let result = action(e, conn, sql);
    if matches!(result, Ok(_) | Err(Error::UncaughtJavaException { .. })) {
        release(e, session, conn)?;
    }
    result
}
pub(in crate::java) fn prepare(
    e: &mut Engine,
    db: u64,
    sql: u64,
    read_only: bool,
) -> Result<u64, Error> {
    let info = construct(
        e,
        &["android/database/sqlite/SQLiteStatementInfo"],
        |_, _, _| Ok(()),
    )?;
    run(e, db, sql, read_only, None, |e, conn, sql| {
        statement::prepare(e, conn, sql, info)
    })?;
    Ok(info)
}
pub(in crate::java) fn execute_for_long(
    e: &mut Engine,
    db: u64,
    sql: u64,
    read_only: bool,
) -> Result<i64, Error> {
    run(e, db, sql, read_only, Some(0), statement::execute_for_long)
}
pub(in crate::java) fn execute_for_changed_row_count(
    e: &mut Engine,
    db: u64,
    sql: u64,
    read_only: bool,
    args: u64,
) -> Result<i32, Error> {
    run(e, db, sql, read_only, Some(0), |e, conn, sql| {
        statement::execute_for_changed_row_count(e, conn, sql, args)
    })
}

// Android 16 SQLiteSession.java:856–879. The window position is absolute,
// while cells passed to the native window are indexed relative to it.
#[derive(Clone, Copy)]
pub(in crate::java) struct WindowRequest {
    pub(in crate::java) id: u64,
    pub(in crate::java) start: i32,
    pub(in crate::java) required: i32,
    pub(in crate::java) count_all: bool,
}
pub(in crate::java) fn execute_for_cursor_window(
    e: &mut Engine,
    db: u64,
    sql: u64,
    bind_args: u64,
    read_only: bool,
    window: WindowRequest,
) -> Result<i32, Error> {
    if sql != 0 && window.id == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "window must not be null.")?,
        });
    }
    let rows = run(e, db, sql, read_only, Some(None), |e, conn, sql| {
        statement::execute_for_cursor_window(e, conn, sql, bind_args, window).map(Some)
    })?;
    if let Some(count) = rows {
        return Ok(count);
    }
    super::cursor_window::clear(e, window.id)?;
    Ok(0)
}
