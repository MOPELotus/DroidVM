//! Android 16 SQLiteConnection.java:235–242,1675–1705,1723–1733,
//! 1814–1817,1946–1960. Only the first "open" operation has no prior
//! slot, SQL or bind arguments. No logging event is synthesized.
use super::{assign, operation, Construction, Engine, Error, Value, LOG, OP, OPS};
use crate::java::{arrays, bootstrap::trace, classes, monitor, system_clock};
const STRING: &str = "Ljava/lang/String;";
const OUTER: &str = "Landroid/database/sqlite/SQLiteConnection;";

fn invalid() -> Error {
    Error::InvalidJavaObject("expected a fresh SQLiteConnection.OperationLog".into())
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
    // All remaining reference and boolean fields retain their fresh Java defaults.
    assign(e, op, OP, "mEndTime", "J", Value::Long(i64::MIN))?;
    assign(e, op, OP, "mCookie", "I", Value::Int(-1))?;
    assign(e, op, OP, "mResultLong", "J", Value::Long(i64::MIN))
}

pub(in crate::java::bootstrap) fn begin_open(e: &mut Engine, log: u64) -> Result<i32, Error> {
    let kind = e.intern_utf16_string(&"open".encode_utf16().collect::<Vec<_>>())?;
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
        let fields = &e.java_instances.values[&log].fields;
        let int = |name: &str| match fields.get(&(LOG.into(), name.into(), "I".into())) {
            Some(&Value::Int(v)) => Ok(v),
            _ => Err(invalid()),
        };
        if int("mIndex")? != -1
            || arrays::length(e, operations)? != 20
            || arrays::get_reference(e, operations, 0)? != 0
        {
            return Err(invalid());
        }
        let generation = int("mGeneration")?;
        let op = operation(e, connection)?;
        arrays::put_reference(e, operations, 0, op)?;
        timestamp(e, op)?;
        let cookie = generation << 8;
        assign(
            e,
            log,
            LOG,
            "mGeneration",
            "I",
            Value::Int(generation.wrapping_add(1)),
        )?;
        assign(e, op, OP, "mCookie", "I", Value::Int(cookie))?;
        assign(e, log, LOG, "mIndex", "I", Value::Int(0))?;
        assign(e, op, OP, "mKind", STRING, Value::Reference(kind))?;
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
