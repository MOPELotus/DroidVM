//! Android 16 SQLiteConnection.java:1454–1477,1505–1537.
use super::{assign, construct, Engine, Error, Value, OWNER};

pub(super) const PREPARED: &str = "android/database/sqlite/SQLiteConnection$PreparedStatement";
const DESCRIPTOR: &str = "Landroid/database/sqlite/SQLiteConnection$PreparedStatement;";
pub(super) const STRING: &str = "Ljava/lang/String;";

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(format!("{owner}.{name}")))
}
pub(super) fn reference(
    e: &Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<u64, Error> {
    match field(e, id, owner, name, ty)? {
        Value::Reference(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
pub(super) fn int(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    match field(e, id, owner, name, "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
pub(super) fn long(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i64, Error> {
    match field(e, id, owner, name, "J")? {
        Value::Long(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
pub(super) fn flag(e: &Engine, id: u64, owner: &str, name: &str) -> Result<bool, Error> {
    match field(e, id, owner, name, "Z")? {
        Value::Boolean(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
pub(super) fn mark(e: &mut Engine, id: u64, name: &str, value: bool) -> Result<(), Error> {
    assign(e, id, PREPARED, name, "Z", Value::Boolean(value))
}
pub(super) fn increment(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    delta: i32,
) -> Result<(), Error> {
    let next = int(e, id, owner, name)?.wrapping_add(delta);
    assign(e, id, owner, name, "I", Value::Int(next))
}
pub(super) fn obtain(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    native: &crate::sqlite::Statement,
    kind: i32,
    seq: i64,
) -> Result<u64, Error> {
    let mut id = reference(e, conn, OWNER, "mPreparedStatementPool", DESCRIPTOR)?;
    if id == 0 {
        id = construct(e, &[PREPARED], |_, _, _| Ok(()))?;
    } else {
        let next = reference(e, id, PREPARED, "mPoolNext", DESCRIPTOR)?;
        assign(
            e,
            conn,
            OWNER,
            "mPreparedStatementPool",
            DESCRIPTOR,
            Value::Reference(next),
        )?;
        assign(
            e,
            id,
            PREPARED,
            "mPoolNext",
            DESCRIPTOR,
            Value::Reference(0),
        )?;
        mark(e, id, "mInCache", false)?;
    }
    for (name, ty, val) in [
        ("mSql", STRING, Value::Reference(sql)),
        ("mStatementPtr", "J", Value::Long(native.ptr as i64)),
        ("mNumParameters", "I", Value::Int(native.params)),
        ("mType", "I", Value::Int(kind)),
        ("mReadOnly", "Z", Value::Boolean(native.read_only)),
        ("mSeqNum", "J", Value::Long(seq)),
    ] {
        assign(e, id, PREPARED, name, ty, val)?;
    }
    Ok(id)
}
pub(super) fn recycle(e: &mut Engine, conn: u64, id: u64) -> Result<(), Error> {
    assign(e, id, PREPARED, "mSql", STRING, Value::Reference(0))?;
    let next = reference(e, conn, OWNER, "mPreparedStatementPool", DESCRIPTOR)?;
    assign(
        e,
        id,
        PREPARED,
        "mPoolNext",
        DESCRIPTOR,
        Value::Reference(next),
    )?;
    assign(
        e,
        conn,
        OWNER,
        "mPreparedStatementPool",
        DESCRIPTOR,
        Value::Reference(id),
    )
}
