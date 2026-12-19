//! Android 16 SQLiteClosable.java:64–78; SQLiteDatabase.java:2395–2399,
//! 2938–2940; SQLiteStatement.java:162–165; SQLiteProgram.java:91–93.
use super::{assign, Engine, Error, Value, CLOSABLE, OWNER};
use crate::java::{constructors::throwable, instances::Construction, monitor};
const THROWABLE: &str = "Ljava/lang/Throwable;";
const STRING: &str = "Ljava/lang/String;";
const STATEMENT: &str = "android/database/sqlite/SQLiteStatement";
const QUERY: &str = "android/database/sqlite/SQLiteQuery";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid SQLiteClosable state".into())
}
fn reference(e: &Engine, id: u64, owner: &str, key: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(owner.into(), key.into(), ty.into())))
    {
        Some(Value::Reference(v)) => Ok(*v),
        _ => Err(invalid()),
    }
}
fn closed(e: &mut Engine, id: u64) -> Result<(), Error> {
    let (kind, text) = if e.java_instances.values[&id].class == OWNER {
        let lock = reference(e, id, OWNER, "mLock", "Ljava/lang/Object;")?;
        let path = monitor::synchronized(e, lock, |e| {
            let config = reference(
                e,
                id,
                OWNER,
                "mConfigurationLocked",
                "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
            )?;
            reference(
                e,
                config,
                "android/database/sqlite/SQLiteDatabaseConfiguration",
                "path",
                STRING,
            )
        })?;
        ("SQLiteDatabase", path)
    } else if e.java_instances.values[&id].class == "android/database/CursorWindow" {
        ("", super::super::cursor_window::to_string(e, id)?)
    } else {
        (
            if e.java_instances.values[&id].class == QUERY {
                "SQLiteQuery"
            } else {
                "SQLiteProgram"
            },
            reference(
                e,
                id,
                "android/database/sqlite/SQLiteProgram",
                "mSql",
                STRING,
            )?,
        )
    };
    let mut units: Vec<_> = "attempt to re-open an already-closed object: "
        .encode_utf16()
        .collect();
    if !kind.is_empty() {
        units.extend(format!("{kind}: ").encode_utf16());
    }
    if text == 0 {
        units.extend("null".encode_utf16());
    } else {
        units.extend_from_slice(&crate::strings::contents(e, text)?);
    }
    let cause = reference(e, id, CLOSABLE, "mClosedBy", THROWABLE)?;
    if cause != 0 && !crate::java::is_throwable(e, cause)? {
        return Err(invalid());
    }
    let message = e.new_utf16_string(&units)?;
    let object = throwable::construct(
        e,
        throwable::ILLEGAL_STATE,
        throwable::Message::Reference(message),
    )?;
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

pub(in crate::java) fn acquire_reference(e: &mut Engine, id: u64) -> Result<(), Error> {
    monitor::synchronized(e, id, |e| {
        let instance = e
            .java_instances
            .values
            .get(&id)
            .filter(|obj| {
                obj.construction == Construction::Complete
                    && matches!(
                        obj.class.as_str(),
                        OWNER | QUERY | STATEMENT | "android/database/CursorWindow"
                    )
            })
            .ok_or_else(invalid)?;
        let Some(Value::Int(count)) =
            instance
                .fields
                .get(&(CLOSABLE.into(), "mReferenceCount".into(), "I".into()))
        else {
            return Err(invalid());
        };
        if *count <= 0 {
            return closed(e, id);
        }
        assign(
            e,
            id,
            CLOSABLE,
            "mReferenceCount",
            "I",
            Value::Int(count.wrapping_add(1)),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        bootstrap::{
            concurrent_map::tests::fixture, new_default, sqlite_open_helper::open::configure_test,
        },
        constructors::class_value::construct,
    };

    #[test]
    fn closed_database_retains_its_cause_and_unmodified_path() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        configure_test(&mut e);
        let path = e.new_string("/db/a@host.db").unwrap();
        let config = e.new_sqlite_configuration(path, 0).unwrap();
        let lock = new_default(&mut e, OWNER, "Ljava/lang/Object;").unwrap();
        let db = construct(&mut e, &[CLOSABLE, OWNER], |e, id, owner| {
            if owner == CLOSABLE {
                return super::super::initialize_closable(e, id);
            }
            assign(
                e,
                id,
                owner,
                "mLock",
                "Ljava/lang/Object;",
                Value::Reference(lock),
            )?;
            assign(
                e,
                id,
                owner,
                "mConfigurationLocked",
                "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
                Value::Reference(config),
            )
        })
        .unwrap();
        acquire_reference(&mut e, db).unwrap();
        let key = (CLOSABLE.into(), "mReferenceCount".into(), "I".into());
        assert_eq!(e.java_instances.values[&db].fields[&key], Value::Int(2));
        let cause = throwable::argument_without_message(&mut e).unwrap();
        for (count, closed_by) in [(0, 0), (-1, cause)] {
            assign(
                &mut e,
                db,
                CLOSABLE,
                "mReferenceCount",
                "I",
                Value::Int(count),
            )
            .unwrap();
            assign(
                &mut e,
                db,
                CLOSABLE,
                "mClosedBy",
                THROWABLE,
                Value::Reference(closed_by),
            )
            .unwrap();
            let Err(Error::UncaughtJavaException { object }) = acquire_reference(&mut e, db) else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                throwable::ILLEGAL_STATE
            );
            assert_eq!(
                reference(&e, object, "java/lang/Throwable", "cause", THROWABLE).unwrap(),
                closed_by
            );
            let msg = throwable::message(&mut e, object).unwrap();
            assert!(crate::strings::contents(&e, msg)
                .unwrap()
                .iter()
                .copied()
                .eq(
                    "attempt to re-open an already-closed object: SQLiteDatabase: /db/a@host.db"
                        .encode_utf16()
                ));
            assert_eq!(e.java_instances.values[&db].fields[&key], Value::Int(count));
            assert!(monitor::unlocked(&e, db).unwrap() && monitor::unlocked(&e, lock).unwrap());
        }
    }
}
