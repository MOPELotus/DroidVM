//! Android 16 ServiceManager.java:43–123 and StatLogger.java:37–87.
mod cache;
mod native;
use super::{array_map, class_value::store, new_default};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    system_clock,
    values::Value,
};
use crate::{Engine, Error};

const OWNER: &str = "android/os/ServiceManager";
const LOGGER: &str = "com/android/internal/util/StatLogger";
const LOGGER_T: &str = "Lcom/android/internal/util/StatLogger;";
const OBJECT: &str = "Ljava/lang/Object;";
const MAP: &str = "Ljava/util/Map;";
const LABELS: &str = "[Ljava/lang/String;";

fn logger(e: &mut Engine) -> Result<u64, Error> {
    let labels = arrays::allocate(e, OWNER, LABELS, 1)?;
    let label = e.intern_utf16_string(&"getService()".encode_utf16().collect::<Vec<_>>())?;
    arrays::put_reference(e, labels, 0, label)?;
    construct(e, &[LOGGER], |e, id, c| {
        let lock = new_default(e, c, OBJECT)?;
        assign(e, id, c, "mLock", OBJECT, Value::Reference(lock))?;
        classes::initialize_engine(e, "android/os/SystemClock", e.current_tid)?;
        let now = system_clock::sample_engine(e, "elapsedRealtime")? as i64;
        assign(
            e,
            id,
            c,
            "mNextTickTime",
            "J",
            Value::Long(now.wrapping_add(1000)),
        )?;
        assign(e, id, c, "SIZE", "I", Value::Int(1))?;
        for (key, ty) in [
            ("mCountStats", "[I"),
            ("mDurationStats", "[J"),
            ("mCallsPerSecond", "[I"),
            ("mMaxCallsPerSecond", "[I"),
            ("mDurationPerSecond", "[J"),
            ("mMaxDurationPerSecond", "[J"),
            ("mMaxDurationStats", "[J"),
        ] {
            let array = arrays::allocate(e, c, ty, 1)?;
            assign(e, id, c, key, ty, Value::Reference(array))?;
        }
        assign(e, id, c, "mLabels", LABELS, Value::Reference(labels))
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJECT)?;
    store(e, OWNER, "sLock", OBJECT, Operand::Reference(lock))?;
    let map = array_map::create(e, 0)?;
    store(e, OWNER, "sCache", MAP, Operand::Reference(map))?;
    // Use the same read-only properties as SystemProperties.native_get_int.
    // The two threshold expressions multiply as int before widening to long.
    for (field, key, default, wide) in [
        (
            "GET_SERVICE_SLOW_THRESHOLD_US_CORE",
            "debug.servicemanager.slow_call_core_ms",
            10,
            true,
        ),
        (
            "GET_SERVICE_SLOW_THRESHOLD_US_NON_CORE",
            "debug.servicemanager.slow_call_ms",
            50,
            true,
        ),
        (
            "GET_SERVICE_LOG_EVERY_CALLS_CORE",
            "debug.servicemanager.log_calls_core",
            100,
            false,
        ),
        (
            "GET_SERVICE_LOG_EVERY_CALLS_NON_CORE",
            "debug.servicemanager.log_calls",
            200,
            false,
        ),
    ] {
        let value = e
            .properties
            .text(key)
            .and_then(crate::java::bytecode::system_properties::integer)
            .unwrap_or(default);
        if wide {
            store(
                e,
                OWNER,
                field,
                "J",
                Operand::Wide(i64::from(value.wrapping_mul(1000)) as u64),
            )?;
        } else {
            store(e, OWNER, field, "I", Operand::Word(value as u32))?;
        }
    }
    let stats = logger(e)?;
    store(e, OWNER, "sStatLogger", LOGGER_T, Operand::Reference(stats))
}

#[cfg(test)]
mod tests;
