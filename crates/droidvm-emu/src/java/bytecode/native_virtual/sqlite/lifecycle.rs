//! Android 16 SQLiteOpenHelper.java:364–372,408–451,494,516,551,569–572,587.
//! SQLiteDatabase.java:248–252,2347–2355,2374–2378.
use super::{
    field, framework_method, invalid, monitor, reference, throwable, version, virtual_method,
    Dispatch, Engine, Error, MemberReference, Register, Returned, Value, CALLBACK, MIGRATE, OWNER,
    STRING,
};
use crate::java::bootstrap::sqlite_session;
const DATABASE: &str = "android/database/sqlite/SQLiteDatabase";

fn member(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(DATABASE.into(), name.into(), ty.into())))
    {
        Some(Value::Reference(value)) => Ok(*value),
        _ => Err(invalid()),
    }
}
pub(super) fn is_open(e: &mut Engine, db: u64) -> Result<bool, Error> {
    let lock = member(e, db, "mLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        Ok(member(
            e,
            db,
            "mConnectionPoolLocked",
            "Landroid/database/sqlite/SQLiteConnectionPool;",
        )? != 0)
    })
}
pub(super) fn read_only(e: &mut Engine, db: u64) -> Result<bool, Error> {
    let lock = member(e, db, "mLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let config = member(
            e,
            db,
            "mConfigurationLocked",
            "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
        )?;
        match e.java_instances.values.get(&config).and_then(|obj| {
            obj.fields.get(&(
                "android/database/sqlite/SQLiteDatabaseConfiguration".into(),
                "openFlags".into(),
                "I".into(),
            ))
        }) {
            Some(Value::Int(n)) => Ok(n & 1 != 0),
            _ => Err(invalid()),
        }
    })
}

pub(super) fn framework_callback(
    e: &mut Engine,
    name: &str,
    args: &[Register],
) -> Result<(), Error> {
    match (name, args) {
        ("onConfigure" | "onOpen", [_, _]) => Ok(()),
        ("onDowngrade", [_, _, Register::Word(old), Register::Word(new)]) => {
            let text = format!(
                "Can't downgrade database from version {} to {}",
                *old as i32, *new as i32
            );
            Err(Error::UncaughtJavaException {
                object: throwable::construct(
                    e,
                    throwable::SQLITE,
                    throwable::Message::Text(&text),
                )?,
            })
        }
        _ => Err(invalid()),
    }
}

fn callback(
    e: &mut Engine,
    id: u64,
    db: u64,
    name: &str,
    versions: Option<(i32, i32)>,
) -> Result<(), Error> {
    let mut args = vec![Register::Reference(id), Register::Reference(db)];
    let descriptor = if let Some((old, new)) = versions {
        args.extend([Register::Word(old as u32), Register::Word(new as u32)]);
        MIGRATE
    } else {
        CALLBACK
    };
    let target = MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let (owner, index) = virtual_method(e, OWNER, &target, id, Dispatch::Virtual)?;
    if owner == OWNER {
        framework_method(e, &owner, index)?;
        return framework_callback(e, name, &args);
    }
    let frame = super::super::resolved_frame(e, owner, index, &args)?;
    match super::super::super::execute_entry(frame, Some(e))? {
        Returned::Void => Ok(()),
        _ => Err(invalid()),
    }
}

fn update(e: &mut Engine, id: u64, db: u64, old: i32, new: i32) -> Result<(), Error> {
    if read_only(e, db)? {
        let version = version::get(e, db)?;
        let name = reference(e, id, "mName", STRING)?;
        let mut message: Vec<_> =
            format!("Can't upgrade read-only database from version {version} to {new}: ")
                .encode_utf16()
                .collect();
        if name == 0 {
            message.extend("null".encode_utf16());
        } else {
            message.extend_from_slice(&crate::strings::contents(e, name)?);
        }
        let text = e.new_utf16_string(&message)?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, throwable::SQLITE, text)?,
        });
    }
    let Value::Int(minimum) = field(e, id, "mMinimumSupportedVersion", "I")? else {
        return Err(invalid());
    };
    if old > 0 && old < minimum {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteOpenHelper.onBeforeDelete".into(),
        ));
    }
    sqlite_session::begin_transaction(e, db)?;
    let result = (|| {
        if old == 0 {
            callback(e, id, db, "onCreate", None)?;
        } else {
            let name = if old > new {
                "onDowngrade"
            } else {
                "onUpgrade"
            };
            callback(e, id, db, name, Some((old, new)))?;
        }
        version::set(e, db, new)?;
        sqlite_session::set_transaction_successful(e, db)
    })();
    sqlite_session::end_transaction(e, db)?;
    result
}

pub(super) fn configure(e: &mut Engine, id: u64, db: u64) -> Result<(), Error> {
    callback(e, id, db, "onConfigure", None)?;
    let old = version::get(e, db)?;
    let Value::Int(new) = field(e, id, "mNewVersion", "I")? else {
        return Err(invalid());
    };
    if old != new {
        update(e, id, db, old, new)?;
    }
    callback(e, id, db, "onOpen", None)
}
