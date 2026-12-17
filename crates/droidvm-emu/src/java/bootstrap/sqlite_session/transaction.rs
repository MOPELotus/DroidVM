//! Android 16 SQLiteDatabase.java:828–884 and SQLiteSession.java:307–493,
//! 1030–1079. The helper uses exclusive transactions without listeners.
//! Only the outer transaction owns a connection and issues SQL.
use super::super::{sqlite_database, sqlite_operation, weak_map};
use super::{
    acquire, assign, construct, reference, release, session_flags, statement, throwable, Engine,
    Error, Value, CONN, SESSION,
};

const TX: &str = "android/database/sqlite/SQLiteSession$Transaction";
const TYPE: &str = "Landroid/database/sqlite/SQLiteSession$Transaction;";
const LISTENER: &str = "Landroid/database/sqlite/SQLiteTransactionListener;";
const STACK: &str = "mTransactionStack";
const POOL: &str = "mTransactionPool";

fn with_database(
    e: &mut Engine,
    db: u64,
    action: impl FnOnce(&mut Engine) -> Result<(), Error>,
) -> Result<(), Error> {
    sqlite_database::acquire_reference(e, db)?;
    let result = action(e);
    if matches!(result, Ok(()) | Err(Error::UncaughtJavaException { .. })) {
        sqlite_database::release_reference(e, db)?;
    }
    result
}

fn reject(e: &mut Engine, message: &str) -> Result<(), Error> {
    let msg = e.new_string(message)?;
    Err(Error::UncaughtJavaException {
        object: throwable::from_reference(e, throwable::ILLEGAL_STATE, msg)?,
    })
}

fn flag(e: &Engine, id: u64, name: &str) -> Result<bool, Error> {
    match weak_map::get(e, id, name, "Z")? {
        Value::Boolean(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn unmarked(e: &mut Engine, id: u64) -> Result<(), Error> {
    if id != 0 && flag(e, id, "mMarkedSuccessful")? {
        return reject(
            e,
            concat!(
                "Cannot perform this operation because the transaction has already ",
                "been marked successful.  The only thing you can do now is call endTransaction()."
            ),
        );
    }
    Ok(())
}

fn current(e: &mut Engine, db: u64) -> Result<(u64, u64), Error> {
    let key = reference(e, db, "mThreadSession", "Ljava/lang/ThreadLocal;")?;
    let session = e.thread_local_get(key)?;
    let tx = reference(e, session, STACK, TYPE)?;
    if tx == 0 {
        reject(
            e,
            "Cannot perform this operation because there is no current transaction.",
        )?;
    }
    Ok((session, tx))
}

fn set_link(e: &mut Engine, session: u64, name: &str, tx: u64) -> Result<(), Error> {
    assign(e, session, SESSION, name, TYPE, Value::Reference(tx))
}

fn push(e: &mut Engine, session: u64, parent: u64) -> Result<(), Error> {
    let pooled = reference(e, session, POOL, TYPE)?;
    let tx = if pooled == 0 {
        construct(e, &[TX], |_, _, _| Ok(()))?
    } else {
        let next = reference(e, pooled, "mParent", TYPE)?;
        set_link(e, session, POOL, next)?;
        for name in ["mMarkedSuccessful", "mChildFailed"] {
            assign(e, pooled, TX, name, "Z", Value::Boolean(false))?;
        }
        pooled
    };
    assign(e, tx, TX, "mMode", "I", Value::Int(2))?;
    assign(e, tx, TX, "mListener", LISTENER, Value::Reference(0))?;
    assign(e, tx, TX, "mParent", TYPE, Value::Reference(parent))?;
    set_link(e, session, STACK, tx)
}

fn execute(e: &mut Engine, conn: u64, sql: &str) -> Result<(), Error> {
    let query = e.intern_utf16_string(&sql.encode_utf16().collect::<Vec<_>>())?;
    statement::execute(e, conn, query)
}

pub(in crate::java) fn begin_transaction(e: &mut Engine, db: u64) -> Result<(), Error> {
    with_database(e, db, |e| {
        let (session, flags) = session_flags(e, db, false)?;
        let top = reference(e, session, STACK, TYPE)?;
        unmarked(e, top)?;
        if top != 0 {
            return push(e, session, top);
        }
        let conn = acquire(e, session, flags)?;
        sqlite_operation::begin_transaction(e, conn, "TRANSACTION-EXCLUSIVE")?;
        let result = execute(e, conn, "BEGIN EXCLUSIVE;").and_then(|()| push(e, session, 0));
        if matches!(result, Err(Error::UncaughtJavaException { .. })) {
            release(e, session, conn)?;
        }
        result
    })
}

pub(in crate::java) fn set_transaction_successful(e: &mut Engine, db: u64) -> Result<(), Error> {
    with_database(e, db, |e| {
        let (_, tx) = current(e, db)?;
        unmarked(e, tx)?;
        assign(e, tx, TX, "mMarkedSuccessful", "Z", Value::Boolean(true))
    })
}

fn finish(e: &mut Engine, session: u64, tx: u64) -> Result<(), Error> {
    if reference(e, tx, "mListener", LISTENER)? != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteTransactionListener".into(),
        ));
    }
    let success = flag(e, tx, "mMarkedSuccessful")? && !flag(e, tx, "mChildFailed")?;
    let parent = reference(e, tx, "mParent", TYPE)?;
    set_link(e, session, STACK, parent)?;
    let pool = reference(e, session, POOL, TYPE)?;
    assign(e, tx, TX, "mParent", TYPE, Value::Reference(pool))?;
    set_link(e, session, POOL, tx)?;
    if parent != 0 {
        if !success {
            assign(e, parent, TX, "mChildFailed", "Z", Value::Boolean(true))?;
        }
        return Ok(());
    }
    let open = reference(e, session, "mOpenDependents", "Ljava/util/ArrayDeque;")?;
    if weak_map::get(e, open, "head", "I")? != weak_map::get(e, open, "tail", "I")? {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteSession.closeOpenDependents".into(),
        ));
    }
    let conn = reference(e, session, "mConnection", CONN)?;
    let result = execute(e, conn, if success { "COMMIT;" } else { "ROLLBACK;" });
    if matches!(result, Ok(()) | Err(Error::UncaughtJavaException { .. })) {
        sqlite_operation::end_transaction(e, conn, success)?;
        release(e, session, conn)?;
    }
    result
}

pub(in crate::java) fn end_transaction(e: &mut Engine, db: u64) -> Result<(), Error> {
    with_database(e, db, |e| {
        let (session, tx) = current(e, db)?;
        finish(e, session, tx)
    })
}
