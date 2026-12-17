//! Android 16 SQLiteClosable.java:86–94,116–128, SQLiteDatabase.java:535–562.
use super::{assign, release_count, Engine, Error, Value, ACTIVE, CLOSABLE, OWNER};
use crate::java::{
    bootstrap::{sqlite_connection_pool, streams::close_guard, weak_map},
    constructors::throwable,
    monitor::synchronized,
};
const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";
const THROWABLE: &str = "Ljava/lang/Throwable;";

fn member(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(name.into()))
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match member(e, id, OWNER, name, ty)? {
        Value::Reference(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

pub(in crate::java) fn close(e: &mut Engine, db: u64) -> Result<(), Error> {
    super::release_reference(e, db)?;
    super::track_closure(e, db)
}

pub(in crate::java::bootstrap) fn track_closure(e: &mut Engine, db: u64) -> Result<(), Error> {
    synchronized(e, db, |e| {
        if member(e, db, CLOSABLE, "mTrackClosure", "Z")? == Value::Boolean(true)
            && member(e, db, CLOSABLE, "mClosedBy", THROWABLE)? == Value::Reference(0)
        {
            let name = e.java_instances.values[&db].class.replace('/', ".");
            let message = e.new_string(&format!("closed by {name}.close()"))?;
            let trace = throwable::closure_trace(e, message)?;
            assign(
                e,
                db,
                CLOSABLE,
                "mClosedBy",
                THROWABLE,
                Value::Reference(trace),
            )?;
        }
        Ok(())
    })
}
pub(in crate::java) fn release_reference(e: &mut Engine, db: u64) -> Result<(), Error> {
    if release_count(e, db)? {
        dispose(e, db)?;
    }
    Ok(())
}
fn dispose(e: &mut Engine, db: u64) -> Result<(), Error> {
    let lock = reference(e, db, "mLock", "Ljava/lang/Object;")?;
    let pool = synchronized(e, lock, |e| {
        let guard = reference(e, db, "mCloseGuardLocked", "Ldalvik/system/CloseGuard;")?;
        if guard != 0 {
            close_guard::close(e, guard)?;
        }
        let pool = reference(e, db, "mConnectionPoolLocked", POOL)?;
        assign(
            e,
            db,
            OWNER,
            "mConnectionPoolLocked",
            POOL,
            Value::Reference(0),
        )?;
        Ok(pool)
    })?;
    let Some(&Value::Reference(map)) = e
        .java_methods
        .classes
        .get(OWNER)
        .and_then(|c| c.fields.get(&("sActiveDatabases".into(), ACTIVE.into())))
    else {
        return Err(Error::InvalidJavaField("sActiveDatabases".into()));
    };
    synchronized(e, map, |e| weak_map::remove_identity(e, map, db))?;
    if pool != 0 {
        sqlite_connection_pool::close(e, pool)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
