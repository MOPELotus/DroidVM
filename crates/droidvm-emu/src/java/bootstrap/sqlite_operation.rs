//! Android 16 SQLiteConnection.java:186–191,1650–1673,1919–1944.
mod arguments;
mod end;
pub(super) use end::{begin_transaction, end_changed, end_deferred, end_open, end_transaction};
mod open;
use super::class_value::store;
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    instances::Construction,
    system_clock,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(super) use open::begin_open;

const CONNECTION: &str = "android/database/sqlite/SQLiteConnection";
const OP: &str = "android/database/sqlite/SQLiteConnection$Operation";
const LOG: &str = "android/database/sqlite/SQLiteConnection$OperationLog";
const OPS: &str = "[Landroid/database/sqlite/SQLiteConnection$Operation;";
const LIMIT: &str = "android/database/sqlite/SQLiteConnection$RateLimiter";
const RING: &str = "com/android/internal/util/RingBuffer";
const TIME: &str = "Ljava/time/format/DateTimeFormatter;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    e.intern_utf16_string(&"MM-dd HH:mm:ss.SSS".encode_utf16().collect::<Vec<_>>())?;
    let field = MemberReference {
        owner: "Ljava/util/Locale;".into(),
        name: "US".into(),
        descriptor: "Ljava/util/Locale;".into(),
    };
    let Operand::Reference(us) = fields::read(e, OP, &field, 2)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    let formatter = e.new_numeric_date_time_formatter("MM-dd HH:mm:ss.SSS", us)?;
    store(e, OP, "sDateTime", TIME, Operand::Reference(formatter))
}

fn enclosing(e: &mut Engine, id: u64, owner: &str, connection: u64) -> Result<(), Error> {
    if !e.java_instances.values.get(&connection).is_some_and(|v| {
        v.class == CONNECTION
            && (v.construction == Construction::Complete
                || v.construction == Construction::Running(e.current_tid))
    }) {
        return Err(Error::InvalidJavaObject(
            "invalid enclosing SQLiteConnection".into(),
        ));
    }
    assign(
        e,
        id,
        owner,
        "this$0",
        "Landroid/database/sqlite/SQLiteConnection;",
        Value::Reference(connection),
    )
}

pub(super) fn operation(e: &mut Engine, connection: u64) -> Result<u64, Error> {
    construct(e, &[OP], |e, id, owner| enclosing(e, id, owner, connection))
}

// SQLiteConnection.java:1615–1629,1672–1673. The initial timestamp gives
// this new limiter a full bucket, even if guest uptime is under 50 minutes.
fn limiter(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[LIMIT], |e, id, owner| {
        assign(e, id, owner, "mMsPerCredit", "J", Value::Long(300_000))?;
        assign(e, id, owner, "mMaxCredits", "I", Value::Int(10))?;
        if e.guest_clock.is_none() {
            return Err(Error::Clock(
                "rate limiter requires Engine::configure_clock".into(),
            ));
        }
        classes::initialize_engine(e, system_clock::OWNER, e.current_tid)?;
        let now = system_clock::sample_engine(e, "uptimeMillis")? as i64;
        assign(
            e,
            id,
            owner,
            "mCreationUptimeMs",
            "J",
            Value::Long(now.wrapping_sub(300_000 * 10)),
        )
    })
}

// RingBuffer.java:34–41,61–65 and SQLiteConnection.java:1666–1669.
// The constructor invokes only the IntFunction. Its Supplier is retained
// with the enclosing OperationLog for later slot creation.
fn ring(e: &mut Engine, log: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, RING, e.current_tid)?;
    let supplier = construct(
        e,
        &["android/database/sqlite/SQLiteConnection$OperationLog$$VmSupplier"],
        |e, id, c| {
            assign(
                e,
                id,
                c,
                "f$0",
                "Landroid/database/sqlite/SQLiteConnection$OperationLog;",
                Value::Reference(log),
            )
        },
    )?;
    construct(
        e,
        &["android/database/sqlite/SQLiteConnection$OperationLog$$VmBacking"],
        |_, _, _| Ok(()),
    )?;
    construct(e, &[RING], |e, id, c| {
        let buffer = arrays::allocate(e, LOG, OPS, 10)?;
        assign(
            e,
            id,
            c,
            "mBuffer",
            "[Ljava/lang/Object;",
            Value::Reference(buffer),
        )?;
        assign(
            e,
            id,
            c,
            "mNewItem",
            "Ljava/util/function/Supplier;",
            Value::Reference(supplier),
        )
    })
}

pub(super) fn new_log(e: &mut Engine, connection: u64) -> Result<u64, Error> {
    construct(e, &[LOG], |e, id, owner| {
        enclosing(e, id, owner, connection)?;
        let ops = arrays::allocate(e, owner, OPS, 20)?;
        assign(e, id, owner, "mOperations", OPS, Value::Reference(ops))?;
        assign(e, id, owner, "mIndex", "I", Value::Int(-1))?;
        let transaction = operation(e, connection)?;
        assign(
            e,
            id,
            owner,
            "mTransaction",
            &OPS[1..],
            Value::Reference(transaction),
        )?;
        assign(e, id, owner, "mResultLong", "J", Value::Long(i64::MIN))?;
        let buffer = ring(e, id)?;
        assign(
            e,
            id,
            owner,
            "mLongOperations",
            &format!("L{RING};"),
            Value::Reference(buffer),
        )?;
        let rate = limiter(e)?;
        assign(
            e,
            id,
            owner,
            "mLongLimiter",
            &format!("L{LIMIT};"),
            Value::Reference(rate),
        )
    })
}

// SQLiteConnection.java:1675–1705,1736–1754,1779–1785. These paths have
// no arguments or one string argument. Results belong to the log until a slow operation is logged.
const STRING: &str = "Ljava/lang/String;";
const EXCEPTION: &str = "Ljava/lang/Exception;";

fn recent(e: &Engine, connection: u64) -> Result<u64, Error> {
    let invalid = || Error::InvalidJavaObject("invalid SQLite connection operation log".into());
    let obj = e
        .java_instances
        .values
        .get(&connection)
        .filter(|v| v.class == CONNECTION && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(log)) = obj.fields.get(&(
        CONNECTION.into(),
        "mRecentOperations".into(),
        format!("L{LOG};"),
    )) else {
        return Err(invalid());
    };
    if !e.java_instances.values.get(&log).is_some_and(|v| {
        v.class == LOG
            && v.construction == Construction::Complete
            && v.fields
                .get(&(LOG.into(), "this$0".into(), format!("L{CONNECTION};")))
                == Some(&Value::Reference(connection))
    }) {
        return Err(invalid());
    }
    Ok(log)
}

fn check_string(e: &Engine, id: u64) -> Result<(), Error> {
    if id != 0 && !crate::strings::is_string(e, id) {
        return Err(Error::InvalidJavaString(
            "expected a SQLite operation string".into(),
        ));
    }
    Ok(())
}

pub(super) fn begin(e: &mut Engine, connection: u64, kind: &str, sql: u64) -> Result<i32, Error> {
    let log = recent(e, connection)?;
    check_string(e, sql)?;
    open::begin(e, log, kind, sql, None)
}
pub(super) fn begin_with_string(
    e: &mut Engine,
    connection: u64,
    kind: &str,
    sql: u64,
    value: u64,
) -> Result<i32, Error> {
    let log = recent(e, connection)?;
    check_string(e, sql)?;
    check_string(e, value)?;
    open::begin(e, log, kind, sql, Some(arguments::Input::Single(value)))
}

pub(super) fn begin_with_args(
    e: &mut Engine,
    connection: u64,
    kind: &str,
    sql: u64,
    args: u64,
) -> Result<i32, Error> {
    let log = recent(e, connection)?;
    check_string(e, sql)?;
    if args == 0 || !crate::java::assignability::reference(e, args, "[Ljava/lang/Object;")? {
        return Err(Error::InvalidJavaObject(
            "expected SQLite bind arguments array".into(),
        ));
    }
    open::begin(e, log, kind, sql, Some(arguments::Input::Array(args)))
}

pub(super) fn set_result_long(e: &mut Engine, connection: u64, value: i64) -> Result<(), Error> {
    let log = recent(e, connection)?;
    assign(e, log, LOG, "mResultLong", "J", Value::Long(value))
}

pub(super) fn set_result_string(e: &mut Engine, connection: u64, value: u64) -> Result<(), Error> {
    let log = recent(e, connection)?;
    check_string(e, value)?;
    assign(
        e,
        log,
        LOG,
        "mResultString",
        STRING,
        Value::Reference(value),
    )
}

pub(super) fn fail_operation(
    e: &mut Engine,
    connection: u64,
    cookie: i32,
    exception: u64,
) -> Result<(), Error> {
    let log = recent(e, connection)?;
    if exception == 0
        || !crate::java::is_throwable(e, exception)?
        || !crate::java::assignability::reference(e, exception, EXCEPTION)?
    {
        return Err(Error::InvalidJavaObject(
            "expected SQLite operation Exception".into(),
        ));
    }
    end::with_operation(e, log, cookie, |e, op| {
        assign(
            e,
            op,
            OP,
            "mException",
            EXCEPTION,
            Value::Reference(exception),
        )
    })
}

pub(super) fn end(e: &mut Engine, connection: u64, cookie: i32) -> Result<(), Error> {
    let log = recent(e, connection)?;
    end_open(e, log, cookie)
}

#[cfg(test)]
mod tests;
