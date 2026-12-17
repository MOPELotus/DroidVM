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
pub(in crate::java::bootstrap) fn ensure_open(e: &mut Engine, pool: u64) -> Result<(), Error> {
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
pub(in crate::java::bootstrap) fn close_available(
    e: &mut Engine,
    pool: u64,
    conn: u64,
) -> Result<(), Error> {
    if let Err(error) = sqlite_connection::close(e, conn) {
        return close_error(e, conn, error);
    }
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
// SQLiteConnectionPool.java:646–657 catches RuntimeException. Preserve
// VM interruptions and Java Errors without rendering them as close failures.
fn close_error(e: &mut Engine, conn: u64, error: Error) -> Result<(), Error> {
    let Error::UncaughtJavaException { object } = error else {
        return Err(error);
    };
    if !crate::java::assignability::reference(e, object, "Ljava/lang/RuntimeException;")? {
        return Err(error);
    }
    // SQLiteConnection.java:1450–1452 uses the original path, not the label.
    let Value::Int(id) = weak_map::get(e, conn, "mConnectionId", "I")? else {
        return Err(Error::InvalidJavaField("mConnectionId".into()));
    };
    let Value::Reference(config) = weak_map::get(e, conn, "mConfiguration", CONFIG)? else {
        return Err(Error::InvalidJavaField("mConfiguration".into()));
    };
    let Value::Reference(path) = config::field(e, config, "path", "Ljava/lang/String;")? else {
        return Err(Error::InvalidJavaField("path".into()));
    };
    let mut units:Vec<_>="Failed to close connection, its fate is now in the hands of the merciful GC: SQLiteConnection: ".encode_utf16().collect();
    units.extend_from_slice(&crate::strings::contents(e, path)?);
    units.extend(format!(" ({id})").encode_utf16());
    emit(e, "e", &units, Some(object))
}
fn emit(e: &mut Engine, level: &str, units: &[u16], exception: Option<u64>) -> Result<(), Error> {
    let message = e.new_utf16_string(units)?;
    let tag = e.intern_utf16_string(&"SQLiteConnectionPool".encode_utf16().collect::<Vec<_>>())?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::invoke(e, level, tag, message, exception)?;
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
        emit(e, "i", &units, None)?;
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
// SQLiteConnectionPool.java:615–631,1143–1153. The two calls from
// executeSql independently take the pool monitor.
fn close_non_primary(e: &mut Engine, pool: u64) -> Result<(), Error> {
    let available = get(e, pool, "mAvailableNonPrimaryConnections", LIST)?;
    for id in array_list::contents(e, available)? {
        super::close_available(e, pool, id)?;
    }
    array_list::clear(e, available)
}

pub(in crate::java::bootstrap) fn schema_changed(e: &mut Engine, pool: u64) -> Result<(), Error> {
    let lock = get(e, pool, "mLock", "Ljava/lang/Object;")?;
    synchronized(e, lock, |e| close_non_primary(e, pool))?;
    synchronized(e, lock, |e| {
        let Value::Long(old) = weak_map::get(e, pool, "mDatabaseSeqNum", "J")? else {
            return Err(Error::InvalidJavaField("mDatabaseSeqNum".into()));
        };
        let seq = old.wrapping_add(1);
        assign(e, pool, OWNER, "mDatabaseSeqNum", "J", Value::Long(seq))?;
        let map = get(e, pool, "mAcquiredConnections", MAP)?;
        weak_map::for_each_key(e, map, |e, conn| {
            sqlite_connection::statement::set_database_seq_num(e, conn, seq)
        })
    })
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
        close_non_primary(e, pool)?;
        let primary = get(e, pool, "mAvailablePrimaryConnection", CONNECTION)?;
        if primary != 0 {
            super::close_available(e, pool, primary)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_logs_the_connection_and_java_exception_but_keeps_vm_errors() {
        let (mut e, config) = super::super::tests::setup();
        let owner = "android/database/sqlite/SQLiteConnection";
        let id = crate::java::instances::allocate(&mut e, owner, CONNECTION).unwrap();
        assign(
            &mut e,
            id,
            owner,
            "mConfiguration",
            CONFIG,
            Value::Reference(config),
        )
        .unwrap();
        assign(&mut e, id, owner, "mConnectionId", "I", Value::Int(42)).unwrap();
        let message = e.new_string("failed").unwrap();
        let object = throwable::from_reference(&mut e, throwable::ILLEGAL_STATE, message).unwrap();
        close_error(&mut e, id, Error::UncaughtJavaException { object }).unwrap();
        assert_eq!(e.main_log.records().back().unwrap(),b"\x06SQLiteConnectionPool\0Failed to close connection, its fate is now in the hands of the merciful GC: SQLiteConnection: :memory: (42)\njava.lang.IllegalStateException: failed\n\0");
        assert!(
            matches!(close_error(&mut e,id,Error::Elf("busy".into())),Err(Error::Elf(message)) if message=="busy")
        );
        assert_eq!(e.main_log.records().len(), 1);
    }
}
