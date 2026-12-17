//! Android 16 SQLiteConnection.java:1745–1751,1787–1837,1994–2057.
//! Only open has no SQL, bind arguments, statement result or failOperation.
mod long;
use super::{
    arrays, assign, classes, operation, system_clock, Construction, Engine, Error, Value, LOG, OP,
    OPS,
};
use crate::java::{
    bootstrap::{
        log, sqlite_configuration as configuration, sqlite_connection_pool as pool, sqlite_debug,
    },
    monitor,
};
const STRING: &str = "Ljava/lang/String;";
const CONFIG: &str = "Landroid/database/sqlite/SQLiteDatabaseConfiguration;";
const OUTER: &str = "Landroid/database/sqlite/SQLiteConnection;";
const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";

fn invalid(name: &str) -> Error {
    Error::InvalidJavaField(format!("SQLite operation: {name}"))
}

fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Result<Value, Error> {
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| invalid(name))?;
    obj.fields
        .get(&(obj.class.clone(), name.into(), ty.into()))
        .cloned()
        .ok_or_else(|| invalid(name))
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, name, ty)? {
        Value::Reference(r) if r != 0 => Ok(r),
        _ => Err(invalid(name)),
    }
}

fn int(e: &Engine, id: u64, name: &str) -> Result<i32, Error> {
    match field(e, id, name, "I")? {
        Value::Int(x) => Ok(x),
        _ => Err(invalid(name)),
    }
}
fn wide(e: &Engine, id: u64, name: &str) -> Result<i64, Error> {
    match field(e, id, name, "J")? {
        Value::Long(x) => Ok(x),
        _ => Err(invalid(name)),
    }
}
fn uptime(e: &Engine) -> Result<i64, Error> {
    if e.guest_clock.is_none() {
        return Err(Error::Clock(
            "SQLite operation requires Engine::configure_clock".into(),
        ));
    }
    Ok(system_clock::sample_engine(e, "uptimeMillis")? as i64)
}

fn write(
    e: &mut Engine,
    priority: &str,
    prefix: &str,
    config: u64,
    name: &str,
) -> Result<(), Error> {
    let Value::Reference(text) = configuration::field(e, config, name, STRING)? else {
        return Err(invalid(name));
    };
    let mut units: Vec<_> = prefix.encode_utf16().collect();
    units.extend_from_slice(&crate::strings::contents(e, text)?);
    let message = e.new_utf16_string(&units)?;
    let tag = e.intern_utf16_string(&"SQLiteConnection".encode_utf16().collect::<Vec<_>>())?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::invoke(e, priority, tag, message, None)?;
    Ok(())
}

fn finish(e: &mut Engine, log: u64, op: u64) -> Result<(), Error> {
    let kind = reference(e, op, "mKind", STRING)?;
    if !crate::strings::contents(e, kind)?
        .iter()
        .copied()
        .eq("open".encode_utf16())
        || field(e, op, "mSql", STRING)? != Value::Reference(0)
        || field(e, op, "mBindArgs", "Ljava/util/ArrayList;")? != Value::Reference(0)
        || field(e, op, "mException", "Ljava/lang/Exception;")? != Value::Reference(0)
    {
        return Err(Error::JavaLinkingUnavailable(
            "non-open SQLite operation".into(),
        ));
    }
    if field(e, op, "mTraced", "Z")? != Value::Boolean(false) {
        return Err(Error::JavaLinkingUnavailable(
            "Trace.asyncTraceEnd requires native event recording".into(),
        ));
    }
    let end = uptime(e)?;
    assign(e, op, OP, "mEndTime", "J", Value::Long(end))?;
    assign(e, op, OP, "mFinished", "Z", Value::Boolean(true))?;
    let elapsed = end.wrapping_sub(wide(e, op, "mStartTime")?);
    let connection = reference(e, log, "this$0", OUTER)?;
    if elapsed > 2000 {
        long::record(e, log, connection, op)?;
    }
    let pool = reference(e, connection, "mPool", POOL)?;
    pool::on_statement_executed(e, pool, elapsed)?;
    if sqlite_debug::should_log_slow(e, elapsed)? {
        for (name, ty) in [("mResultLong", "J"), ("mResultString", STRING)] {
            let value = field(e, log, name, ty)?;
            assign(e, op, OP, name, ty, value)?;
        }
        // open() never calls failOperation, even when nativeOpen throws.
        let config = reference(e, pool, "mConfiguration", CONFIG)?;
        let prefix = format!("open took {elapsed}ms - succeeded, path=");
        write(e, "d", &prefix, config, "path")?;
    }
    Ok(())
}

pub(in crate::java::bootstrap) fn end_open(
    e: &mut Engine,
    log: u64,
    cookie: i32,
) -> Result<(), Error> {
    let slots = reference(e, log, "mOperations", OPS)?;
    monitor::synchronized(e, slots, |e| {
        let op = arrays::get_reference(e, slots, cookie & 0xff)?;
        if op != 0 && int(e, op, "mCookie")? == cookie {
            finish(e, log, op)?;
        }
        Ok(())
    })
}
