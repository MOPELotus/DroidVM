//! Android 16 SQLiteConnectionPool.java:253–289,582–589,615–621,644–657,1108–1113.
use super::{
    assign, close_guard, config, get, Engine, Error, Value, CONFIG, CONNECTION, GUARD, LIST, MAP,
    OWNER,
};
use crate::java::{
    array_list,
    bootstrap::{log, sqlite_connection, weak_map},
    classes,
    constructors::throwable,
    monitor::synchronized,
};

const THROWABLE: &str = "Ljava/lang/Throwable;";
fn ensure_open(e: &mut Engine, pool: u64) -> Result<(), Error> {
    match weak_map::get(e, pool, "mIsOpen", "Z")? {
        Value::Boolean(true) => Ok(()),
        Value::Boolean(false) => {
            let cause = get(e, pool, "mClosedBy", THROWABLE)?;
            let message = e.intern_utf16_string(
                &"Cannot perform this operation because the connection pool has been closed."
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )?;
            let object = throwable::from_reference(e, throwable::ILLEGAL_STATE, message)?;
            assign(
                e,
                object,
                "java/lang/Throwable",
                "cause",
                THROWABLE,
                Value::Reference(cause),
            )?;
            Err(Error::UncaughtJavaException { object })
        }
        _ => Err(Error::InvalidJavaField("mIsOpen".into())),
    }
}
fn close_available(e: &mut Engine, pool: u64, conn: u64) -> Result<(), Error> {
    sqlite_connection::close(e, conn)?;
    if get(
        e,
        pool,
        "mIdleConnectionHandler",
        "Landroid/database/sqlite/SQLiteConnectionPool$IdleConnectionHandler;",
    )? != 0
    {
        return Err(Error::JavaLinkingUnavailable(
            "IdleConnectionHandler.connectionClosed".into(),
        ));
    }
    Ok(())
}
fn pending(e: &mut Engine, pool: u64) -> Result<(), Error> {
    let acquired = get(e, pool, "mAcquiredConnections", MAP)?;
    let Value::Int(count) = weak_map::get(e, acquired, "size", "I")? else {
        return Err(Error::InvalidJavaField("size".into()));
    };
    if count != 0 {
        let config = get(e, pool, "mConfiguration", CONFIG)?;
        let Value::Reference(label) = config::field(e, config, "label", "Ljava/lang/String;")?
        else {
            return Err(Error::InvalidJavaField("label".into()));
        };
        let mut units: Vec<_> = "The connection pool for ".encode_utf16().collect();
        units.extend_from_slice(&crate::strings::contents(e, label)?);
        units.extend(format!(" has been closed but there are still {count} connections in use.  They will be closed as they are released back to the pool.").encode_utf16());
        let message = e.new_utf16_string(&units)?;
        let tag =
            e.intern_utf16_string(&"SQLiteConnectionPool".encode_utf16().collect::<Vec<_>>())?;
        classes::initialize_engine(e, log::OWNER, e.current_tid)?;
        log::invoke(e, "i", tag, message, None)?;
    }
    if get(
        e,
        pool,
        "mConnectionWaiterQueue",
        "Landroid/database/sqlite/SQLiteConnectionPool$ConnectionWaiter;",
    )? != 0
    {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteConnectionPool.wakeConnectionWaitersLocked".into(),
        ));
    }
    Ok(())
}
pub(in crate::java::bootstrap) fn close(e: &mut Engine, pool: u64) -> Result<(), Error> {
    let guard = get(e, pool, "mCloseGuard", GUARD)?;
    if guard != 0 {
        close_guard::close(e, guard)?;
    }
    let lock = get(e, pool, "mLock", "Ljava/lang/Object;")?;
    synchronized(e, lock, |e| {
        ensure_open(e, pool)?;
        assign(e, pool, OWNER, "mIsOpen", "Z", Value::Boolean(false))?;
        let msg = e.intern_utf16_string(
            &"SQLiteConnectionPool.close()"
                .encode_utf16()
                .collect::<Vec<_>>(),
        )?;
        let trace = throwable::closure_trace(e, msg)?;
        assign(
            e,
            pool,
            OWNER,
            "mClosedBy",
            THROWABLE,
            Value::Reference(trace),
        )?;
        let available = get(e, pool, "mAvailableNonPrimaryConnections", LIST)?;
        for id in array_list::contents(e, available)? {
            close_available(e, pool, id)?;
        }
        array_list::clear(e, available)?;
        let primary = get(e, pool, "mAvailablePrimaryConnection", CONNECTION)?;
        if primary != 0 {
            close_available(e, pool, primary)?;
            assign(
                e,
                pool,
                OWNER,
                "mAvailablePrimaryConnection",
                CONNECTION,
                Value::Reference(0),
            )?;
        }
        pending(e, pool)
    })
}
