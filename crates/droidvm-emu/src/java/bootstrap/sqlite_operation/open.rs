//! Android 16 SQLiteConnection.java:235–242,1675–1705,1723–1733,
//! 1814–1817,1946–1960. Reuse the twenty slots in generation order.
use super::{assign, operation, Construction, Engine, Error, Value, LOG, OP, OPS};
use crate::java::{arrays, bootstrap::trace, classes, monitor, system_clock};
const STRING: &str = "Ljava/lang/String;";
const OUTER: &str = "Landroid/database/sqlite/SQLiteConnection;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid SQLiteConnection.OperationLog".into())
}

fn timestamp(e: &mut Engine, op: u64) -> Result<(), Error> {
    if e.guest_clock.is_none() {
        return Err(Error::Clock(
            "SQLite operation requires Engine::configure_clock".into(),
        ));
    }
    classes::initialize_engine(e, system_clock::SYSTEM, e.current_tid)?;
    let wall = system_clock::sample_engine(e, "currentTimeMillis")? as i64;
    assign(e, op, OP, "mStartWallTime", "J", Value::Long(wall))?;
    classes::initialize_engine(e, system_clock::OWNER, e.current_tid)?;
    let uptime = system_clock::sample_engine(e, "uptimeMillis")? as i64;
    assign(e, op, OP, "mStartTime", "J", Value::Long(uptime))?;
    for (name, ty) in [
        ("mKind", STRING),
        ("mSql", STRING),
        ("mException", super::EXCEPTION),
        ("mResultString", STRING),
    ] {
        assign(e, op, OP, name, ty, Value::Reference(0))?;
    }
    super::arguments::clear(e, op)?;
    for name in ["mFinished", "mTraced"] {
        assign(e, op, OP, name, "Z", Value::Boolean(false))?;
    }
    assign(e, op, OP, "mEndTime", "J", Value::Long(i64::MIN))?;
    assign(e, op, OP, "mCookie", "I", Value::Int(-1))?;
    assign(e, op, OP, "mResultLong", "J", Value::Long(i64::MIN))
}

pub(in crate::java::bootstrap) fn begin_open(e: &mut Engine, log: u64) -> Result<i32, Error> {
    begin(e, log, "open", 0, None)
}

pub(super) fn begin(
    e: &mut Engine,
    log: u64,
    kind: &str,
    sql: u64,
    argument: Option<super::arguments::Input>,
) -> Result<i32, Error> {
    let kind = e.intern_utf16_string(&kind.encode_utf16().collect::<Vec<_>>())?;
    let obj = e
        .java_instances
        .values
        .get(&log)
        .filter(|v| v.class == LOG && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let field = |name: &str, ty: &str| {
        obj.fields
            .get(&(LOG.into(), name.into(), ty.into()))
            .cloned()
            .ok_or_else(invalid)
    };
    let Value::Reference(operations) = field("mOperations", OPS)? else {
        return Err(invalid());
    };
    let Value::Reference(connection) = field("this$0", OUTER)? else {
        return Err(invalid());
    };
    assign(e, log, LOG, "mResultLong", "J", Value::Long(i64::MIN))?;
    assign(e, log, LOG, "mResultString", STRING, Value::Reference(0))?;
    monitor::synchronized(e, operations, |e| {
        let (op, cookie) = new_operation_locked(e, log, connection, operations, kind)?;
        assign(e, op, OP, "mSql", STRING, Value::Reference(sql))?;
        if let Some(value) = argument {
            super::arguments::append(e, op, value)?;
        }
        let traced = trace::database_enabled(e)?;
        assign(e, op, OP, "mTraced", "Z", Value::Boolean(traced))?;
        if traced {
            return Err(Error::JavaLinkingUnavailable(
                "Trace.asyncTraceBegin requires native event recording".into(),
            ));
        }
        Ok(cookie)
    })
}

// Called with mOperations held. Android 16 SQLiteConnection.java:1723–1733.
pub(super) fn new_operation_locked(
    e: &mut Engine,
    log: u64,
    connection: u64,
    operations: u64,
    kind: u64,
) -> Result<(u64, i32), Error> {
    let fields = &e.java_instances.values[&log].fields;
    let int = |name: &str| match fields.get(&(LOG.into(), name.into(), "I".into())) {
        Some(&Value::Int(v)) => Ok(v),
        _ => Err(invalid()),
    };
    let old = int("mIndex")?;
    if !(-1..20).contains(&old) || arrays::length(e, operations)? != 20 {
        return Err(invalid());
    }
    let index = (old + 1) % 20;
    let generation = int("mGeneration")?;
    let mut op = arrays::get_reference(e, operations, index)?;
    if op == 0 {
        op = operation(e, connection)?;
        arrays::put_reference(e, operations, index, op)?;
    } else {
        let obj = e
            .java_instances
            .values
            .get(&op)
            .filter(|v| v.class == OP && v.construction == Construction::Complete)
            .ok_or_else(invalid)?;
        if obj.fields.get(&(OP.into(), "this$0".into(), OUTER.into()))
            != Some(&Value::Reference(connection))
        {
            return Err(invalid());
        }
    }
    timestamp(e, op)?;
    let cookie = (generation << 8) | index;
    assign(
        e,
        log,
        LOG,
        "mGeneration",
        "I",
        Value::Int(generation.wrapping_add(1)),
    )?;
    assign(e, op, OP, "mCookie", "I", Value::Int(cookie))?;
    assign(e, log, LOG, "mIndex", "I", Value::Int(index))?;
    assign(e, op, OP, "mKind", STRING, Value::Reference(kind))?;
    Ok((op, cookie))
}
