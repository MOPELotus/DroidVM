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
