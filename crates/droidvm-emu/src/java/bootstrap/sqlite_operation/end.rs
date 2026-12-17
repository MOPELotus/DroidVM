//! Android 16 SQLiteConnection.java:1745–1751,1787–1837,1994–2057.
//! Open and SQL statements share the same ring buffer.
mod describe;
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
    emit(e, priority, &units)
}
fn emit(e: &mut Engine, priority: &str, units: &[u16]) -> Result<(), Error> {
    let message = e.new_utf16_string(units)?;
    let tag = e.intern_utf16_string(&"SQLiteConnection".encode_utf16().collect::<Vec<_>>())?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::invoke(e, priority, tag, message, None)?;
    Ok(())
}

fn finish(e: &mut Engine, log: u64, op: u64) -> Result<Option<(u64, i64)>, Error> {
    if field(e, op, "mTraced", "Z")? != Value::Boolean(false) {
        return Err(Error::JavaLinkingUnavailable(
            "Trace.asyncTraceEnd requires native event recording".into(),
        ));
    }
    let connection = reference(e, log, "this$0", OUTER)?;
    let elapsed = finish_locked(e, log, connection, op)?;
    let pool = reference(e, connection, "mPool", POOL)?;
    pool::on_statement_executed(e, pool, elapsed)?;
    Ok(sqlite_debug::should_log_slow(e, elapsed)?.then_some((pool, elapsed)))
}

// SQLiteConnection.java:1745–1757,1788–1811. Deferred logging reacquires
// the operation lock after the completion and pool accounting updates.
fn write_log(
    e: &mut Engine,
    log: u64,
    op: u64,
    pool: u64,
    elapsed: i64,
    extra: Option<&[u16]>,
) -> Result<(), Error> {
    for (name, ty) in [("mResultLong", "J"), ("mResultString", STRING)] {
        let value = field(e, log, name, ty)?;
        assign(e, op, OP, name, ty, value)?;
    }
    let config = reference(e, pool, "mConfiguration", CONFIG)?;
    describe::write(e, op, elapsed, config, extra)
}

pub(in crate::java::bootstrap) fn end_open(
    e: &mut Engine,
    log: u64,
    cookie: i32,
) -> Result<(), Error> {
    with_operation(e, log, cookie, |e, op| {
        if let Some((pool, elapsed)) = finish(e, log, op)? {
            write_log(e, log, op, pool, elapsed, None)?;
        }
        Ok(())
    })
}

pub(super) fn with_operation(
    e: &mut Engine,
    log: u64,
    cookie: i32,
    action: impl FnOnce(&mut Engine, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    let slots = reference(e, log, "mOperations", OPS)?;
    monitor::synchronized(e, slots, |e| {
        if let Some(op) = lookup(e, slots, cookie)? {
            action(e, op)?;
        }
        Ok(())
    })
}

pub(in crate::java::bootstrap) fn end_changed(
    e: &mut Engine,
    connection: u64,
    cookie: i32,
    rows: i32,
) -> Result<(), Error> {
    end_deferred(e, connection, cookie, |_| {
        Ok(format!("changedRows={rows}").encode_utf16().collect())
    })
}

// SQLiteConnection.java:1065–1073,1745–1757. Format the optional
// diagnostic only for a slow operation and outside the operation lock.
pub(in crate::java::bootstrap) fn end_deferred(
    e: &mut Engine,
    connection: u64,
    cookie: i32,
    detail: impl FnOnce(&mut Engine) -> Result<Vec<u16>, Error>,
) -> Result<(), Error> {
    let log = super::recent(e, connection)?;
    let mut pending = None;
    with_operation(e, log, cookie, |e, op| {
        pending = finish(e, log, op)?;
        Ok(())
    })?;
    if let Some((pool, elapsed)) = pending {
        let extra = detail(e)?;
        with_operation(e, log, cookie, |e, op| {
            write_log(e, log, op, pool, elapsed, Some(&extra))
        })?;
    }
    Ok(())
}

fn finish_locked(e: &mut Engine, log: u64, connection: u64, op: u64) -> Result<i64, Error> {
    let end = uptime(e)?;
    assign(e, op, OP, "mEndTime", "J", Value::Long(end))?;
    assign(e, op, OP, "mFinished", "Z", Value::Boolean(true))?;
    let elapsed = end.wrapping_sub(wide(e, op, "mStartTime")?);
    if elapsed > 2000 {
        long::record(e, log, connection, op)?;
    }
    Ok(elapsed)
}

// Android 16 SQLiteConnection.java:311–319,1706–1717,1759–1770. The
// transaction spans multiple statements, possibly more than the entire ring.
pub(in crate::java::bootstrap) fn begin_transaction(
    e: &mut Engine,
    connection: u64,
    mode: &str,
) -> Result<(), Error> {
    let log = super::recent(e, connection)?;
    let slots = reference(e, log, "mOperations", OPS)?;
    let kind = e.intern_utf16_string(&mode.encode_utf16().collect::<Vec<_>>())?;
    monitor::synchronized(e, slots, |e| {
        let (op, _) = super::open::new_operation_locked(e, log, connection, slots, kind)?;
        let tx = reference(e, log, "mTransaction", &OPS[1..])?;
        // Operation.start clears mTraced. beginTransaction never sets it.
        long::copy_from(e, tx, op)
    })
}

pub(in crate::java::bootstrap) fn end_transaction(
    e: &mut Engine,
    connection: u64,
    successful: bool,
) -> Result<(), Error> {
    let log = super::recent(e, connection)?;
    let slots = reference(e, log, "mOperations", OPS)?;
    monitor::synchronized(e, slots, |e| {
        let tx = reference(e, log, "mTransaction", &OPS[1..])?;
        assign(
            e,
            tx,
            OP,
            "mResultLong",
            "J",
            Value::Long(i64::from(successful)),
        )?;
        let elapsed = finish_locked(e, log, connection, tx)?;
        let cookie = int(e, tx, "mCookie")?;
        if let Some(op) = lookup(e, slots, cookie)? {
            long::copy_from(e, op, tx)?;
        }
        assign(e, tx, OP, "mStartWallTime", "J", Value::Long(-1))?;
        // recordEndTransaction ignores this result. No Log.d or pool counter.
        sqlite_debug::should_log_slow(e, elapsed)?;
        Ok(())
    })
}

fn lookup(e: &Engine, slots: u64, cookie: i32) -> Result<Option<u64>, Error> {
    let op = arrays::get_reference(e, slots, cookie & 0xff)?;
    Ok((op != 0 && int(e, op, "mCookie")? == cookie).then_some(op))
}
