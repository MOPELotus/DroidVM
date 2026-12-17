//! Android 16 SQLiteConnection.java:105–110,200–211.
mod cache;
mod diagnose;
mod locale;
mod pragma;
mod sql_type;
pub(super) use sql_type::{STATEMENT_ATTACH, STATEMENT_DDL};
pub(super) mod statement;
use super::{
    shapes::set_array,
    sqlite_operation::{begin_open, end_open, new_log},
};
use crate::{Engine, Error};

const OWNER: &str = "android/database/sqlite/SQLiteConnection";
const STRINGS: &str = "[Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    set_array(e, OWNER, "EMPTY_STRING_ARRAY", STRINGS, 0)?;
    set_array(e, OWNER, "EMPTY_BYTE_ARRAY", "[B", 0)
}

use super::{sqlite_configuration as configuration, streams::close_guard};
use crate::java::{
    constructors::{assign, class_value::construct},
    values::Value,
};

const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";
const GUARD: &str = "Ldalvik/system/CloseGuard;";
const CONFIG: &str = "Landroid/database/sqlite/SQLiteDatabaseConfiguration;";
const LOG: &str = "Landroid/database/sqlite/SQLiteConnection$OperationLog;";
const CACHE: &str = "Landroid/database/sqlite/SQLiteConnection$PreparedStatementCache;";

#[derive(Debug, PartialEq, Eq)]
pub(in crate::java) struct NativeOpen {
    pub(in crate::java) path: u64,
    pub(in crate::java) open_flags: i32,
    pub(in crate::java) label: u64,
    pub(in crate::java) enable_trace: bool,
    pub(in crate::java) enable_profile: bool,
    pub(in crate::java) lookaside_slot_size: i32,
    pub(in crate::java) lookaside_slot_count: i32,
}

fn number(e: &Engine, config: u64, name: &str) -> Result<i32, Error> {
    match configuration::field(e, config, name, "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn text(e: &Engine, config: u64, name: &str) -> Result<u64, Error> {
    match configuration::field(e, config, name, "Ljava/lang/String;")? {
        Value::Reference(v) if crate::strings::is_string(e, v) => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

// SQLiteConnection.java:239–242. Read the holder only after beginOperation.
fn parameters(e: &mut Engine, config: u64, path: u64) -> Result<NativeOpen, Error> {
    let open_flags = number(e, config, "openFlags")?;
    let label = text(e, config, "label")?;
    let debug = e.sqlite_debug_flags()?;
    Ok(NativeOpen {
        path,
        open_flags,
        label,
        enable_trace: debug.sql_statements,
        enable_profile: debug.sql_time,
        lookaside_slot_size: number(e, config, "lookasideSlotSize")?,
        lookaside_slot_count: number(e, config, "lookasideSlotCount")?,
    })
}

fn native_open(e: &mut Engine, args: &NativeOpen) -> Result<u64, Error> {
    use crate::java::constructors::throwable;
    let name = crate::strings::encode_art_utf8(&crate::strings::contents(e, args.path)?);
    crate::strings::contents(e, args.label)?;
    if e.sqlite.is_some() {
        let list = e.adjusted_default_locale_list()?;
        let tags = super::locale_list::language_tags(e, list)?;
        let tags = crate::strings::contents(e, tags)?;
        if !tags.iter().copied().eq("en".encode_utf16())
            && !tags.iter().copied().eq("en-US".encode_utf16())
        {
            return Err(Error::JavaLinkingUnavailable(
                "SQLite UNICODE requires en or en-US".into(),
            ));
        }
    }
    match e.open_sqlite_file(
        &name,
        args.open_flags,
        args.lookaside_slot_size,
        args.lookaside_slot_count,
    )? {
        Ok(ptr) if args.enable_trace || args.enable_profile => {
            e.close_sqlite_file(ptr)?;
            Err(Error::JavaLinkingUnavailable(
                "SQLite trace/profile callbacks".into(),
            ))
        }
        Ok(ptr) => Ok(ptr),
        Err(code) => {
            let class = if code & 255 == 14 {
                throwable::SQLITE_CANT_OPEN
            } else {
                throwable::SQLITE
            };
            let object = throwable::construct_native(
                e,
                class,
                throwable::Message::Text(&format!("could not open database (code {code})")),
            )?;
            Err(Error::UncaughtJavaException { object })
        }
    }
}

// SQLiteConnection.java:112–123,186–198,215–224,235–242.
// An unsuccessful open must never publish an available connection.
pub(in crate::java) fn open(
    e: &mut Engine,
    pool: u64,
    source: u64,
    id: i32,
    primary: bool,
) -> Result<u64, Error> {
    let mut log = 0;
    let mut config = 0;
    let connection = construct(e, &[OWNER], |e, obj, owner| {
        let guard = close_guard::get(e)?;
        assign(e, obj, owner, "mCloseGuard", GUARD, Value::Reference(guard))?;
        assign(e, obj, owner, "mPool", POOL, Value::Reference(pool))?;
        log = new_log(e, obj)?;
        assign(
            e,
            obj,
            owner,
            "mRecentOperations",
            LOG,
            Value::Reference(log),
        )?;
        config = configuration::copy(e, source)?;
        assign(
            e,
            obj,
            owner,
            "mConfiguration",
            CONFIG,
            Value::Reference(config),
        )?;
        assign(e, obj, owner, "mConnectionId", "I", Value::Int(id))?;
        assign(
            e,
            obj,
            owner,
            "mIsPrimaryConnection",
            "Z",
            Value::Boolean(primary),
        )?;
        // SQLiteDatabaseConfiguration.java:222–224, SQLiteDatabase.OPEN_READONLY.
        let read_only = number(e, config, "openFlags")? & 1 != 0;
        assign(
            e,
            obj,
            owner,
            "mIsReadOnlyConnection",
            "Z",
            Value::Boolean(read_only),
        )?;
        let size = number(e, config, "maxSqlCacheSize")?;
        let cache = cache::new(e, obj, size)?;
        assign(
            e,
            obj,
            owner,
            "mPreparedStatementCache",
            CACHE,
            Value::Reference(cache),
        )?;
        let closer =
            e.intern_utf16_string(&"SQLiteConnection.close".encode_utf16().collect::<Vec<_>>())?;
        close_guard::open(e, guard, closer)
    })?;
    let path = text(e, config, "path")?;
    let cookie = begin_open(e, log)?;
    let args = parameters(e, config, path)?;
    let result = native_open(e, &args);
    let handle = result.as_ref().ok().copied();
    let opened = finish_native_open(e, connection, log, cookie, result)
        .and_then(|()| configure(e, connection));
    if let (Err(error), Some(ptr)) = (&opened, handle) {
        if let Error::UncaughtJavaException { object } = error {
            if crate::java::assignability::reference(
                e,
                *object,
                "Landroid/database/sqlite/SQLiteException;",
            )? {
                close(e, connection)?;
            }
        } else {
            // A VM interruption is not a Java return. Reclaim the unpublished
            // handle without calling Java finally blocks or masking that error.
            let _ = abort_open(e, connection, ptr);
        }
    }
    opened
}

// Android 16 SQLiteConnection.java:231–233,291–308, dispose(false).
pub(super) fn close(e: &mut Engine, connection: u64) -> Result<(), Error> {
    use super::sqlite_operation;
    let guard = statement::guard(e, connection)?;
    if guard != 0 {
        close_guard::close(e, guard)?;
    }
    let ptr = statement::db(e, connection)?;
    if ptr == 0 {
        return Ok(());
    }
    let cookie = sqlite_operation::begin(e, connection, "close", 0)?;
    let result = dispose_handle(e, connection, ptr);
    if matches!(result, Ok(()) | Err(Error::UncaughtJavaException { .. })) {
        sqlite_operation::end(e, connection, cookie)?;
    }
    result
}

fn abort_open(e: &mut Engine, connection: u64, ptr: u64) -> Result<(), Error> {
    // Drop idle Java cache entries first. A VM failure can interrupt a
    // statement before caching or releasing it, or while holding a lock.
    // In every case the native abort owns any remaining statements.
    let _ = statement::evict_all(e, connection);
    e.abort_sqlite_open(ptr)?;
    assign(e, connection, OWNER, "mConnectionPtr", "J", Value::Long(0))
}

fn dispose_handle(e: &mut Engine, connection: u64, ptr: u64) -> Result<(), Error> {
    statement::evict_all(e, connection)?;
    e.close_sqlite_file(ptr)?;
    assign(e, connection, OWNER, "mConnectionPtr", "J", Value::Long(0))
}

fn configure(e: &mut Engine, connection: u64) -> Result<u64, Error> {
    pragma::configure(e, connection)?;
    locale::configure(e, connection)?;
    let config = pragma::Connection::read(e, connection)?.config;
    check_custom_configuration(e, config)?;
    Ok(connection)
}

// SQLiteConnection.java:526–553. All three loops are skipped only when
// the connection's own copied collections are empty.
fn check_custom_configuration(e: &Engine, config: u64) -> Result<(), Error> {
    let collection = |name: &str, ty: &str| match configuration::field(e, config, name, ty)? {
        Value::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    };
    for (name, method) in [
        (
            "customScalarFunctions",
            "nativeRegisterCustomScalarFunction",
        ),
        (
            "customAggregateFunctions",
            "nativeRegisterCustomAggregateFunction",
        ),
    ] {
        let map = collection(name, "Landroid/util/ArrayMap;")?;
        if super::array_map::size(e, map)? != 0 {
            return Err(Error::JavaLinkingUnavailable(format!(
                "SQLiteConnection.{method}"
            )));
        }
    }
    let list = collection("perConnectionSql", "Ljava/util/ArrayList;")?;
    if crate::java::array_list::indexed_storage(e, list)?.1 != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteConnection.executePerConnectionSqlFromConfiguration".into(),
        ));
    }
    Ok(())
}

// SQLiteConnection.java:215–225,235–279,291–307. A VM error suspends
// execution at nativeOpen. Only a Java return or throw reaches finally.
fn finish_native_open(
    e: &mut Engine,
    connection: u64,
    log: u64,
    cookie: i32,
    result: Result<u64, Error>,
) -> Result<(), Error> {
    match result {
        Ok(ptr) => {
            assign(
                e,
                connection,
                OWNER,
                "mConnectionPtr",
                "J",
                Value::Long(ptr as i64),
            )?;
            end_open(e, log, cookie)
        }
        Err(Error::UncaughtJavaException { object }) => {
            if object == 0 || !crate::java::is_throwable(e, object)? {
                return Err(Error::InvalidJavaObject(
                    "invalid nativeOpen exception".into(),
                ));
            }
            let object = if crate::java::assignability::reference(
                e,
                object,
                "Landroid/database/sqlite/SQLiteCantOpenDatabaseException;",
            )? {
                diagnose::wrap(e, connection, object)?
            } else {
                object
            };
            end_open(e, log, cookie)?;
            if crate::java::assignability::reference(
                e,
                object,
                "Landroid/database/sqlite/SQLiteException;",
            )? {
                let instance = &e.java_instances.values[&connection];
                let Value::Reference(guard) =
                    instance.fields[&(OWNER.into(), "mCloseGuard".into(), GUARD.into())]
                else {
                    return Err(Error::InvalidJavaField("mCloseGuard".into()));
                };
                // A thrown nativeOpen has not assigned mConnectionPtr. There
                // is no native connection to close or statement cache to evict.
                if guard != 0 {
                    close_guard::close(e, guard)?;
                }
            }
            Err(Error::UncaughtJavaException { object })
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod finish_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, assignability, instances};

    pub(super) fn engine(priority: u8) -> Engine {
        let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[
            "user.language=en".into()
        ]))
        .unwrap();
        e.configure_application_uid(110_123).unwrap();
        e.configure_build_debuggable(false).unwrap();
        e.configure_android_log("example", Some(priority)).unwrap();
        e
    }

    #[test]
    fn native_arguments_preserve_path_label_flags_and_lookaside_from_the_snapshot() {
        for priority in [2, 4] {
            let mut e = engine(priority);
            let path = e.new_string("/data/user@host.db").unwrap();
            let source = configuration::new(&mut e, path, 0x1000_0001).unwrap();
            for (name, n) in [("lookasideSlotSize", 128), ("lookasideSlotCount", 32)] {
                assign(
                    &mut e,
                    source,
                    configuration::OWNER,
                    name,
                    "I",
                    Value::Int(n),
                )
                .unwrap();
            }
            let snapshot = configuration::copy(&mut e, source).unwrap();
            assign(
                &mut e,
                source,
                configuration::OWNER,
                "openFlags",
                "I",
                Value::Int(0),
            )
            .unwrap();
            let label = text(&e, snapshot, "label").unwrap();
            assert_ne!(label, path);
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, label).unwrap()).unwrap(),
                "/data/XX@YY"
            );
            let file = text(&e, snapshot, "path").unwrap();
            assert_eq!(
                parameters(&mut e, snapshot, file).unwrap(),
                NativeOpen {
                    path,
                    open_flags: 0x1000_0001,
                    label,
                    enable_trace: priority == 2,
                    enable_profile: priority == 2,
                    lookaside_slot_size: 128,
                    lookaside_slot_count: 32,
                }
            );
        }
    }

    #[test]
    fn allocations_register_separate_finalizers_and_reuse_empty_arrays() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let allocate =
            |e: &mut Engine| instances::allocate(e, OWNER, &format!("L{OWNER};")).unwrap();
        let a = allocate(&mut e);
        let arrays = |e: &Engine| {
            let get = |name: &str, ty: &str| {
                let Value::Reference(id) =
                    e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
                else {
                    panic!()
                };
                assert_eq!(arrays::descriptor(e, id), Some(ty));
                assert_eq!(arrays::length(e, id).unwrap(), 0);
                id
            };
            (
                get("EMPTY_STRING_ARRAY", STRINGS),
                get("EMPTY_BYTE_ARRAY", "[B"),
            )
        };
        let original = arrays(&e);
        let b = allocate(&mut e);
        assert_eq!(original, arrays(&e));
        let finalizer = |id| e.java_instances.values[&id].finalizer.unwrap();
        assert_ne!(finalizer(a), finalizer(b));
        assert!(assignability::reference(
            &mut e,
            a,
            "Landroid/os/CancellationSignal$OnCancelListener;"
        )
        .unwrap());
    }
}
