//! Android 16 SQLiteConnectionPool.java:404–459,715–741,969–1042.
//! Single primary connection. Contention and expansion need guest scheduling.
use super::{assign, reference, synchronized, throwable, Engine, Error, Value, OBJECT};
use crate::java::{
    array_list,
    bootstrap::{sqlite_connection, weak_map},
    classes,
};
const OWNER: &str = "android/database/sqlite/SQLiteConnectionPool";
const STATUS: &str = "android/database/sqlite/SQLiteConnectionPool$AcquiredConnectionStatus";
const CONNECTION: &str = "android/database/sqlite/SQLiteConnection";
const TY: &str = "Landroid/database/sqlite/SQLiteConnection;";
const MAP: &str = "Ljava/util/WeakHashMap;";

fn unavailable(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("SQLiteConnectionPool.{reason}"))
}
fn state(e: &mut Engine, message: &str) -> Result<Error, Error> {
    let message = e.new_string(message)?;
    Ok(Error::UncaughtJavaException {
        object: throwable::from_reference(e, throwable::ILLEGAL_STATE, message)?,
    })
}
fn normal(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, STATUS, e.current_tid)?;
    match e.java_methods.classes[STATUS].fields[&("NORMAL".into(), format!("L{STATUS};"))] {
        Value::Reference(v) if v != 0 => Ok(v),
        _ => Err(Error::InvalidJavaField(
            "AcquiredConnectionStatus.NORMAL".into(),
        )),
    }
}
fn idle(e: &Engine, pool: u64) -> Result<(), Error> {
    if reference(
        e,
        pool,
        "mIdleConnectionHandler",
        "Landroid/database/sqlite/SQLiteConnectionPool$IdleConnectionHandler;",
    )? != 0
    {
        return Err(unavailable("IdleConnectionHandler"));
    }
    Ok(())
}
pub(super) fn acquire(e: &mut Engine, pool: u64, flags: i32) -> Result<u64, Error> {
    let lock = reference(e, pool, "mLock", OBJECT)?;
    let conn = synchronized(e, lock, |e| {
        if weak_map::get(e, pool, "mIsOpen", "Z")? != Value::Boolean(true) {
            return Err(unavailable("throwIfClosedLocked with close cause"));
        }
        let conn = reference(e, pool, "mAvailablePrimaryConnection", TY)?;
        if conn == 0 {
            return Err(unavailable("waitForConnection without available primary"));
        }
        if flags & 2 == 0 {
            let list = reference(
                e,
                pool,
                "mAvailableNonPrimaryConnections",
                "Ljava/util/ArrayList;",
            )?;
            if array_list::indexed_storage(e, list)?.1 != 0
                || weak_map::get(e, pool, "mMaxConnectionPoolSize", "I")? != Value::Int(1)
            {
                return Err(unavailable("tryAcquireNonPrimaryConnectionLocked"));
            }
        }
        let map = reference(e, pool, "mAcquiredConnections", MAP)?;
        assign(
            e,
            pool,
            OWNER,
            "mAvailablePrimaryConnection",
            TY,
            Value::Reference(0),
        )?;
        assign(
            e,
            conn,
            CONNECTION,
            "mOnlyAllowReadOnlyOperations",
            "Z",
            Value::Boolean(flags & 1 != 0),
        )?;
        let status = normal(e)?;
        weak_map::put_identity(e, map, conn, status)?;
        Ok(conn)
    })?;
    synchronized(e, lock, |e| idle(e, pool))?;
    Ok(conn)
}

pub(super) fn release(e: &mut Engine, pool: u64, conn: u64) -> Result<(), Error> {
    let lock = reference(e, pool, "mLock", OBJECT)?;
    synchronized(e, lock, |e| {
        idle(e, pool)?;
        let map = reference(e, pool, "mAcquiredConnections", MAP)?;
        let status = weak_map::remove_identity(e, map, conn)?;
        if status == 0 {
            return Err(state(e,"Cannot perform this operation because the specified connection was not acquired from this pool or has already been released.")?);
        }
        if weak_map::get(e, pool, "mIsOpen", "Z")? == Value::Boolean(false) {
            return sqlite_connection::close(e, conn);
        }
        if status != normal(e)?
            || weak_map::get(e, conn, "mIsPrimaryConnection", "Z")? != Value::Boolean(true)
        {
            return Err(unavailable("recycleConnectionLocked"));
        }
        assign(
            e,
            pool,
            OWNER,
            "mAvailablePrimaryConnection",
            TY,
            Value::Reference(conn),
        )?;
        if reference(
            e,
            pool,
            "mConnectionWaiterQueue",
            "Landroid/database/sqlite/SQLiteConnectionPool$ConnectionWaiter;",
        )? != 0
        {
            return Err(unavailable("wakeConnectionWaitersLocked"));
        }
        Ok(())
    })
}
