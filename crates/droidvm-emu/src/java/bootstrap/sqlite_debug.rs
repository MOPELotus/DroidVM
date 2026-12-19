//! Android 16 SQLiteDebug.java:43–94. This holder initializes separately
//! from `SQLiteDebug` and samples the guest's logging state exactly once.
use super::{class_value::store, log, process};
use crate::java::{
    bytecode::{system_properties::boolean, Returned},
    classes,
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const HOLDER: &str = "android/database/sqlite/SQLiteDebug$NoPreloadHolder";
const STRING: &str = "Ljava/lang/String;";
const UID_KEY: &str = "SLOW_QUERY_THRESHOLD_UID_PROP";
const DETAILED: &str = "db.log.detailed";
const QUOTED: &str = "debug.sqlite.no_double_quoted_strs";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SqliteDebugFlags {
    pub sql_statements: bool,
    pub sql_time: bool,
    pub no_double_quoted_strs: bool,
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    // The guest property store has no per-tag log.tag overrides.
    for name in [
        "DEBUG_SQL_LOG",
        "DEBUG_SQL_STATEMENTS",
        "DEBUG_SQL_TIME",
        "DEBUG_LOG_SLOW_QUERIES",
    ] {
        let enabled = e.main_log.is_loggable(2);
        store(e, HOLDER, name, "Z", Operand::Word(u32::from(enabled)))?;
    }
    classes::initialize_engine(e, "android/os/Process", e.current_tid)?;
    process::declared(e, "android/os/Process", "myUid", "()I")?;
    let Returned::Word(uid) = process::invoke(e, "myUid", &[])? else {
        return Err(Error::InvalidJavaMethod("invalid Process.myUid".into()));
    };
    let key = e.new_string(&format!("db.log.slow_query_threshold.{uid}"))?;
    store(e, HOLDER, UID_KEY, STRING, Operand::Reference(key))?;
    classes::initialize_engine(e, "android/os/Build", e.current_tid)?;
    let debug = e
        .build_debuggable
        .ok_or_else(|| Error::DeviceProfile("missing Build.IS_DEBUGGABLE".into()))?;
    let detailed = debug && boolean(e.properties.text(DETAILED), 0) != 0;
    store(
        e,
        HOLDER,
        "DEBUG_LOG_DETAILED",
        "Z",
        Operand::Word(u32::from(detailed)),
    )?;
    let quoted = boolean(e.properties.text(QUOTED), 0);
    store(
        e,
        HOLDER,
        "NO_DOUBLE_QUOTED_STRS",
        "Z",
        Operand::Word(quoted),
    )
}

impl Engine {
    /// Read SQLiteDebug.NoPreloadHolder after its guest class initialization.
    pub fn sqlite_debug_flags(&mut self) -> Result<SqliteDebugFlags, Error> {
        classes::initialize_engine(self, HOLDER, self.current_tid)?;
        let fields = &self.java_methods.classes[HOLDER].fields;
        let read = |name: &str| match fields.get(&(name.into(), "Z".into())) {
            Some(Value::Boolean(value)) => Ok(*value),
            _ => Err(Error::InvalidJavaField(name.into())),
        };
        Ok(SqliteDebugFlags {
            sql_statements: read("DEBUG_SQL_STATEMENTS")?,
            sql_time: read("DEBUG_SQL_TIME")?,
            no_double_quoted_strs: read("NO_DOUBLE_QUOTED_STRS")?,
        })
    }
}

// Android 16 SQLiteDebug.java:69–78,114–121. The log switch is cached,
// but both thresholds are read afresh for each statement.
pub(super) fn should_log_slow(e: &mut Engine, millis: i64) -> Result<bool, Error> {
    classes::initialize_engine(e, HOLDER, e.current_tid)?;
    let fields = &e.java_methods.classes[HOLDER].fields;
    match fields.get(&("DEBUG_LOG_SLOW_QUERIES".into(), "Z".into())) {
        Some(Value::Boolean(false)) => return Ok(false),
        Some(Value::Boolean(true)) => {}
        _ => return Err(Error::InvalidJavaField("DEBUG_LOG_SLOW_QUERIES".into())),
    }
    let threshold = |name: &str| -> Result<i32, Error> {
        let Some(&Value::Reference(key)) = fields.get(&(name.into(), STRING.into())) else {
            return Err(Error::InvalidJavaField(name.into()));
        };
        let property = String::from_utf16(&crate::strings::contents(e, key)?)
            .map_err(|_| Error::InvalidJavaString(name.into()))?;
        Ok(e.properties
            .text(&property)
            .and_then(crate::java::bytecode::system_properties::integer)
            .unwrap_or(i32::MAX))
    };
    Ok(millis >= i64::from(threshold("SLOW_QUERY_THRESHOLD_PROP")?.min(threshold(UID_KEY)?)))
}

// Android 16 SQLiteCursor.java:145–150. Only the first window requests a count.
pub(super) fn log_cursor_count(e: &mut Engine, count: i32) -> Result<(), Error> {
    classes::initialize_engine(e, HOLDER, e.current_tid)?;
    match e.java_methods.classes[HOLDER]
        .fields
        .get(&("DEBUG_SQL_LOG".into(), "Z".into()))
    {
        Some(Value::Boolean(false)) => return Ok(()),
        Some(Value::Boolean(true)) => {}
        _ => return Err(Error::InvalidJavaField("DEBUG_SQL_LOG".into())),
    }
    let tag = e.new_string("SQLiteCursor")?;
    let text = e.new_string(&format!(
        "received count(*) from native_fill_window: {count}"
    ))?;
    log::invoke(e, "d", tag, text, None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::concurrent_map::tests::fixture;

    #[test]
    fn captures_uid_and_flags_once_per_guest() {
        for (debug, priority) in [(true, 2), (false, 4)] {
            let mut e = fixture();
            crate::jni::start_main(&mut e).unwrap();
            e.configure_application_uid(110_123).unwrap();
            e.configure_build_debuggable(debug).unwrap();
            e.configure_android_log("example", Some(priority)).unwrap();
            e.properties.test_property(DETAILED, "yes").unwrap();
            e.properties.test_property(QUOTED, "on").unwrap();
            let flags = e.sqlite_debug_flags().unwrap();
            assert_eq!(
                flags,
                SqliteDebugFlags {
                    sql_statements: priority == 2,
                    sql_time: priority == 2,
                    no_double_quoted_strs: true,
                }
            );
            let fields = &e.java_methods.classes[HOLDER].fields;
            for (name, expected) in [
                ("DEBUG_SQL_LOG", priority == 2),
                ("DEBUG_LOG_SLOW_QUERIES", priority == 2),
                ("DEBUG_LOG_DETAILED", debug),
            ] {
                assert_eq!(fields[&(name.into(), "Z".into())], Value::Boolean(expected));
            }
            let Value::Reference(id) =
                e.java_methods.classes[HOLDER].fields[&(UID_KEY.into(), STRING.into())]
            else {
                panic!()
            };
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, id).unwrap()).unwrap(),
                "db.log.slow_query_threshold.110123"
            );
            log_cursor_count(&mut e, 7).unwrap();
            assert_eq!(
                e.main_log.records().back().map(Vec::as_slice),
                (priority == 2).then_some(
                    b"\x03SQLiteCursor\0received count(*) from native_fill_window: 7\0".as_slice()
                )
            );
            e.configure_android_log("example", Some(8)).unwrap();
            e.properties.test_property(QUOTED, "false").unwrap();
            assert_eq!(e.sqlite_debug_flags().unwrap(), flags);
        }
    }

    #[test]
    fn uid_and_build_are_required_only_at_first_use() {
        for uid in [false, true] {
            let mut e = fixture();
            crate::jni::start_main(&mut e).unwrap();
            if uid {
                e.configure_application_uid(10_000).unwrap();
            }
            let Err(Error::DeviceProfile(message)) = e.sqlite_debug_flags() else {
                panic!()
            };
            assert!(
                message.contains(if uid { "IS_DEBUGGABLE" } else { "UID" }),
                "{message}"
            );
        }
    }
}
