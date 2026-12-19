//! Android 16 SQLiteConnection.java:1036–1047,1236–1276 and
//! DatabaseUtils.java:420–434. Use the runtime class of each bind argument.
use super::{db, log, objects, ptr, throwable, Engine, Error, PREPARED};
use crate::{
    java::{arrays, assignability, instances::Construction, values::Value},
    strings,
};

#[derive(Clone, Copy)]
pub(super) enum Bindings {
    Empty,
    Text(u64),
    Array(u64),
}
impl Bindings {
    pub(super) fn begin(
        self,
        e: &mut Engine,
        conn: u64,
        kind: &str,
        sql: u64,
    ) -> Result<i32, Error> {
        match self {
            Self::Empty | Self::Array(0) => log::begin(e, conn, kind, sql),
            Self::Text(text) => log::begin_with_string(e, conn, kind, sql, text),
            Self::Array(args) => log::begin_with_args(e, conn, kind, sql, args),
        }
    }
    pub(super) fn bind(self, e: &mut Engine, conn: u64, stmt: u64) -> Result<(), Error> {
        let expected = objects::int(e, stmt, PREPARED, "mNumParameters")?;
        let count = match self {
            Self::Empty | Self::Array(0) => 0,
            Self::Text(_) => 1,
            Self::Array(args) => {
                if !assignability::reference(e, args, "[Ljava/lang/Object;")? {
                    return Err(Error::InvalidJavaObject(
                        "SQLite bind arguments must be an Object[]".into(),
                    ));
                }
                arrays::length(e, args)? as i32
            }
        };
        if expected != count {
            let message = e.new_string(&format!(
                "Expected {expected} bind arguments but {count} were provided."
            ))?;
            return Err(Error::UncaughtJavaException {
                object: throwable::from_reference(e, throwable::SQLITE_BIND, message)?,
            });
        }
        if count == 0 {
            return Ok(());
        }
        let database = db(e, conn)?;
        let handle = ptr(e, stmt)?;
        match self {
            Self::Text(text) => {
                e.sqlite_bind_first_text(database, handle, &strings::contents(e, text)?)
            }
            Self::Array(args) => {
                for i in 0..count {
                    let value = arrays::get_reference(e, args, i)?;
                    bind_value(e, database, handle, i + 1, value)?;
                }
                Ok(())
            }
            Self::Empty => Ok(()),
        }
    }
}

fn bind_value(e: &mut Engine, db: u64, stmt: u64, index: i32, value: u64) -> Result<(), Error> {
    if value == 0 {
        return e.sqlite_bind_text(db, stmt, index, None);
    }
    if strings::is_string(e, value) {
        return e.sqlite_bind_text(db, stmt, index, Some(&strings::contents(e, value)?));
    }
    if arrays::descriptor(e, value) == Some("[B") {
        let data = arrays::primitive_bytes(e, value)?.to_vec();
        return e.sqlite_bind_blob(db, stmt, index, &data);
    }
    let invalid = || Error::InvalidJavaObject("invalid SQLite bind argument".into());
    let instance = e
        .java_instances
        .values
        .get(&value)
        .filter(|obj| obj.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let kind = match instance.class.as_str() {
        "java/lang/Byte" => "B",
        "java/lang/Short" => "S",
        "java/lang/Integer" => "I",
        "java/lang/Long" => "J",
        "java/lang/Boolean" => "Z",
        "java/lang/Float" => "F",
        "java/lang/Double" => "D",
        _ => {
            let text = crate::java::bytecode::object_text(e, value)?;
            return e.sqlite_bind_text(db, stmt, index, Some(&strings::contents(e, text)?));
        }
    };
    let field = instance
        .fields
        .get(&(instance.class.clone(), "value".into(), kind.into()))
        .ok_or_else(invalid)?;
    let number = match *field {
        Value::Byte(n) => i64::from(n),
        Value::Short(n) => i64::from(n),
        Value::Int(n) => i64::from(n),
        Value::Long(n) => n,
        Value::Boolean(b) => i64::from(b),
        Value::FloatBits(bits) => {
            return e.sqlite_bind_double(db, stmt, index, f64::from(f32::from_bits(bits)))
        }
        Value::DoubleBits(bits) => {
            return e.sqlite_bind_double(db, stmt, index, f64::from_bits(bits))
        }
        _ => return Err(invalid()),
    };
    e.sqlite_bind_long(db, stmt, index, number)
}
