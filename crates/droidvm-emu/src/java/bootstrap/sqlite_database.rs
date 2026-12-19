//! Android 16 SQLiteDatabase.java:94–106,210–215,526–531.
//! Initializing the class creates an empty registry before any database opens.
mod dispose;
mod execute;
pub(in crate::java) use execute::{exec_sql, exec_sql_with_args};
pub(in crate::java) mod version;
use super::{class_value::store, new_default};
use crate::java::{
    arrays, bytecode::system_properties, constructors::assign, fields::Operand, values::Value,
};
use crate::{Engine, Error};
pub(super) use dispose::track_closure;
pub(in crate::java) use dispose::{close, release_reference};

use droidvm_apk::dex::Method;

pub(in crate::java) const DB_METHODS: &[(&str, &str)] = &[
    (
        "rawQuery",
        "(Ljava/lang/String;[Ljava/lang/String;)Landroid/database/Cursor;",
    ),
    ("beginTransaction", "()V"),
    ("setTransactionSuccessful", "()V"),
    ("endTransaction", "()V"),
    ("inTransaction", "()Z"),
    ("isDbLockedByCurrentThread", "()Z"),
    ("getVersion", "()I"),
    ("setVersion", "(I)V"),
    ("execSQL", "(Ljava/lang/String;)V"),
    ("execSQL", "(Ljava/lang/String;[Ljava/lang/Object;)V"),
];

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    DB_METHODS
        .iter()
        .copied()
        .filter(move |_| class == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

const OWNER: &str = "android/database/sqlite/SQLiteDatabase";
pub(in crate::java) const CLOSABLE: &str = "android/database/sqlite/SQLiteClosable";
const ACTIVE: &str = "Ljava/util/WeakHashMap;";
const STRINGS: &str = "[Ljava/lang/String;";
const CLOSE_IDLE: &str = "persist.debug.sqlite.close_idle_connections";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let close = system_properties::boolean(e.properties.text(CLOSE_IDLE), 0);
    store(
        e,
        OWNER,
        "DEBUG_CLOSE_IDLE_CONNECTIONS",
        "Z",
        Operand::Word(close),
    )?;
    let map = new_default(e, OWNER, ACTIVE)?;
    store(
        e,
        OWNER,
        "sActiveDatabases",
        ACTIVE,
        Operand::Reference(map),
    )?;
    let clauses = [
        "",
        " OR ROLLBACK ",
        " OR ABORT ",
        " OR FAIL ",
        " OR IGNORE ",
        " OR REPLACE ",
    ];
    let array = arrays::allocate(e, OWNER, STRINGS, clauses.len() as i32)?;
    for (i, literal) in clauses.iter().enumerate() {
        let text = e.intern_utf16_string(&literal.encode_utf16().collect::<Vec<_>>())?;
        arrays::put_reference(e, array, i as i32, text)?;
    }
    store(
        e,
        OWNER,
        "CONFLICT_VALUES",
        STRINGS,
        Operand::Reference(array),
    )
}

mod acquire;
pub(in crate::java) use acquire::acquire_reference;

// SQLiteClosable.java:29–45. SQLiteDatabase sets mTrackClosure itself
// only after subclass field initializers have run (SQLiteDatabase.java:491).
pub(in crate::java) fn initialize_closable(e: &mut Engine, id: u64) -> Result<(), Error> {
    assign(e, id, CLOSABLE, "mReferenceCount", "I", Value::Int(1))?;
    assign(e, id, CLOSABLE, "mTrackClosure", "Z", Value::Boolean(false))?;
    assign(
        e,
        id,
        CLOSABLE,
        "mClosedBy",
        "Ljava/lang/Throwable;",
        Value::Reference(0),
    )
}

// Android 16 SQLiteClosable.java:86–94. Invoke the virtual callback
// only after dropping the reference count monitor.
pub(super) fn release_count(e: &mut Engine, id: u64) -> Result<bool, Error> {
    crate::java::monitor::synchronized(e, id, |e| {
        let Some(Value::Int(count)) = e.java_instances.values.get(&id).and_then(|v| {
            v.fields
                .get(&(CLOSABLE.into(), "mReferenceCount".into(), "I".into()))
        }) else {
            return Err(Error::InvalidJavaField("mReferenceCount".into()));
        };
        let next = count.wrapping_sub(1);
        assign(e, id, CLOSABLE, "mReferenceCount", "I", Value::Int(next))?;
        Ok(next == 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        classes::{self, State},
        constructors,
        instances::{self, Construction},
    };

    fn vm() -> Engine {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e
    }
    fn initialize_class(e: &mut Engine) {
        classes::initialize_engine(e, OWNER, e.current_tid).unwrap();
    }
    fn slot(e: &Engine, name: &str, descriptor: &str) -> u64 {
        let Value::Reference(id) =
            e.java_methods.classes[OWNER].fields[&(name.into(), descriptor.into())]
        else {
            panic!("expected reference {name}")
        };
        assert_ne!(id, 0);
        id
    }

    #[test]
    fn system_property_is_sampled_once_and_defaults_to_false() {
        for (input, expected) in [
            (None, false),
            (Some("on"), true),
            (Some("0"), false),
            (Some("invalid"), false),
        ] {
            let mut e = vm();
            if let Some(value) = input {
                e.properties.test_property(CLOSE_IDLE, value).unwrap();
            }
            initialize_class(&mut e);
            e.properties
                .test_property(CLOSE_IDLE, if expected { "0" } else { "1" })
                .unwrap();
            initialize_class(&mut e);
            assert_eq!(
                e.java_methods.classes[OWNER].fields
                    [&("DEBUG_CLOSE_IDLE_CONNECTIONS".into(), "Z".into())],
                Value::Boolean(expected)
            );
        }
    }

    #[test]
    fn class_initialization_creates_one_empty_registry_and_interns_conflict_clauses() {
        let mut e = vm();
        initialize_class(&mut e);
        assert_eq!(e.java_methods.classes[CLOSABLE].state, State::Initialized);
        let map = slot(&e, "sActiveDatabases", ACTIVE);
        let m = &e.java_instances.values[&map];
        assert_eq!(m.class, "java/util/WeakHashMap");
        assert_eq!(m.construction, Construction::Complete);
        assert_eq!(
            m.fields[&(m.class.clone(), "size".into(), "I".into())],
            Value::Int(0)
        );
        let clauses = slot(&e, "CONFLICT_VALUES", STRINGS);
        assert_eq!(arrays::length(&e, clauses).unwrap(), 6);
        for (index, name) in ["NONE", "ROLLBACK", "ABORT", "FAIL", "IGNORE", "REPLACE"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                e.java_methods.classes[OWNER].fields[&(format!("CONFLICT_{name}"), "I".into())],
                Value::Int(index as i32)
            );
            let expected = if index == 0 {
                String::new()
            } else {
                format!(" OR {name} ")
            };
            let literal = e
                .intern_utf16_string(&expected.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            assert_eq!(
                arrays::get_reference(&e, clauses, index as i32).unwrap(),
                literal
            );
        }
        let fields = &e.java_methods.classes[OWNER].fields;
        assert_eq!(fields.len(), 31);
        assert_eq!(
            fields[&("ENABLE_LEGACY_COMPATIBILITY_WAL".into(), "I".into())],
            Value::Int(i32::MIN)
        );
        initialize_class(&mut e);
        assert_eq!(slot(&e, "sActiveDatabases", ACTIVE), map);
        assert_eq!(slot(&e, "CONFLICT_VALUES", STRINGS), clauses);
        assert!(!e.java_instances.values.values().any(|v| v.class == OWNER));
    }

    #[test]
    fn superclass_construction_starts_at_one_and_does_not_open_or_complete_a_database() {
        let mut e = vm();
        assert!(
            instances::allocate(&mut e, OWNER, "Landroid/database/sqlite/SQLiteClosable;").is_err()
        );
        let id =
            instances::allocate(&mut e, OWNER, "Landroid/database/sqlite/SQLiteDatabase;").unwrap();
        assert!(e.java_instances.values[&id].finalizer.is_some());
        let run = |e: &mut Engine| constructors::invoke_super(e, id, CLOSABLE, "()V", None);
        assert!(run(&mut e).is_err());
        e.java_instances.values.get_mut(&id).unwrap().construction =
            Construction::Running(e.current_tid);
        run(&mut e).unwrap();
        assert!(run(&mut e).is_err());
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.construction, Construction::Running(e.current_tid));
        assert!(obj.constructed_owners.contains(CLOSABLE));
        assert!(obj.constructed_owners.contains("java/lang/Object"));
        assert!(!obj.constructed_owners.contains(OWNER));
        for (name, ty, expected) in [
            ("mReferenceCount", "I", Value::Int(1)),
            ("mTrackClosure", "Z", Value::Boolean(false)),
            ("mClosedBy", "Ljava/lang/Throwable;", Value::Reference(0)),
        ] {
            assert_eq!(
                obj.fields[&(CLOSABLE.into(), name.into(), ty.into())],
                expected
            );
        }
        assert_eq!(
            obj.fields[&(
                OWNER.into(),
                "mConnectionPoolLocked".into(),
                "Landroid/database/sqlite/SQLiteConnectionPool;".into()
            )],
            Value::Reference(0)
        );
    }
}
