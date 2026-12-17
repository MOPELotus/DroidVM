//! Android 16 SQLiteConnectionPool.java:84–194,1077–1087.
mod dispose;
use super::{new_default, sqlite_configuration as config, streams::close_guard};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
pub(super) use dispose::{close, close_available, ensure_open, schema_changed};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/database/sqlite/SQLiteConnectionPool";
const GUARD: &str = "Ldalvik/system/CloseGuard;";
const CONFIG: &str = "Landroid/database/sqlite/SQLiteDatabaseConfiguration;";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicLong;";
const MAP: &str = "Ljava/util/WeakHashMap;";
const LIST: &str = "Ljava/util/ArrayList;";

fn initialize_fields(e: &mut Engine, id: u64) -> Result<(), Error> {
    let guard = close_guard::get(e)?;
    assign(e, id, OWNER, "mCloseGuard", GUARD, Value::Reference(guard))?;
    for (name, ty) in [
        ("mLock", "Ljava/lang/Object;"),
        (
            "mConnectionLeaked",
            "Ljava/util/concurrent/atomic/AtomicBoolean;",
        ),
        ("mAvailableNonPrimaryConnections", LIST),
    ] {
        let value = new_default(e, OWNER, ty)?;
        assign(e, id, OWNER, name, ty, Value::Reference(value))?;
    }
    assign(e, id, OWNER, "mDatabaseSeqNum", "J", Value::Long(1))?;
    for name in ["mTotalStatementsTime", "mTotalStatementsCount"] {
        let counter = e.new_atomic_long(0)?;
        assign(e, id, OWNER, name, ATOMIC, Value::Reference(counter))?;
    }
    let map = new_default(e, OWNER, MAP)?;
    assign(
        e,
        id,
        OWNER,
        "mAcquiredConnections",
        MAP,
        Value::Reference(map),
    )
}

impl Engine {
    /// Construct the pool without acquiring or publishing the primary connection.
    pub fn new_sqlite_connection_pool(&mut self, source: u64) -> Result<u64, Error> {
        construct(self, &[OWNER], |e, id, owner| {
            initialize_fields(e, id)?;
            let copy = config::copy(e, source)?;
            assign(
                e,
                id,
                owner,
                "mConfiguration",
                CONFIG,
                Value::Reference(copy),
            )?;
            let mode = e.sqlite_resolve_journal_mode(copy)?;
            let size = if config::journal::matches_mode(e, mode, "WAL")? {
                e.sqlite_wal_connection_pool_size()?
            } else {
                1
            };
            assign(
                e,
                id,
                owner,
                "mMaxConnectionPoolSize",
                "I",
                Value::Int(size),
            )?;
            let timeout = MemberReference {
                owner: CONFIG.into(),
                name: "idleConnectionTimeoutMs".into(),
                descriptor: "J".into(),
            };
            if !matches!(fields::read_instance(e,owner,&timeout,1,copy)?,Operand::Wide(v) if v==i64::MAX as u64)
            {
                return Err(Error::JavaLinkingUnavailable(
                    "SQLiteConnectionPool: BackgroundThread.getHandler() for finite idle timeout"
                        .into(),
                ));
            }
            Ok(())
        })
    }
}

// Android 16 SQLiteConnectionPool.java:213–239,539–544.
const CONNECTION: &str = "Landroid/database/sqlite/SQLiteConnection;";

fn get(e: &mut Engine, pool: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let member = MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    match fields::read_instance(e, OWNER, &member, 2, pool)? {
        Operand::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

pub(in crate::java) fn open(e: &mut Engine, source: u64) -> Result<u64, Error> {
    use crate::java::{classes, constructors::throwable, monitor};
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    if source == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "configuration must not be null.")?,
        });
    }
    let pool = e.new_sqlite_connection_pool(source)?;
    let copy = get(e, pool, "mConfiguration", CONFIG)?;
    let next = MemberReference {
        owner: format!("L{OWNER};"),
        name: "mNextConnectionId".into(),
        descriptor: "I".into(),
    };
    let Operand::Word(id) = fields::read_instance(e, OWNER, &next, 0, pool)? else {
        return Err(Error::InvalidJavaField(next.name));
    };
    assign(
        e,
        pool,
        OWNER,
        "mNextConnectionId",
        "I",
        Value::Int(id.wrapping_add(1) as i32),
    )?;
    let primary = super::sqlite_connection::open(e, pool, copy, id as i32, true)?;
    assign(
        e,
        pool,
        OWNER,
        "mAvailablePrimaryConnection",
        CONNECTION,
        Value::Reference(primary),
    )?;
    let lock = get(e, pool, "mLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        if get(
            e,
            pool,
            "mIdleConnectionHandler",
            "Landroid/database/sqlite/SQLiteConnectionPool$IdleConnectionHandler;",
        )? != 0
        {
            return Err(Error::JavaLinkingUnavailable(
                "IdleConnectionHandler.connectionReleased".into(),
            ));
        }
        Ok(())
    })?;
    assign(e, pool, OWNER, "mIsOpen", "Z", Value::Boolean(true))?;
    let guard = get(e, pool, "mCloseGuard", GUARD)?;
    let closer = e.intern_utf16_string(
        &"SQLiteConnectionPool.close"
            .encode_utf16()
            .collect::<Vec<_>>(),
    )?;
    close_guard::open(e, guard, closer)?;
    Ok(pool)
}

impl Engine {
    /// Attempt to open the primary connection. Propagate the original guest failure.
    pub fn open_sqlite_connection_pool(&mut self, source: u64) -> Result<u64, Error> {
        open(self, source)
    }
}

// SQLiteConnectionPool.java:575–578. No guest scheduling or Java callback
// occurs inside either individual AtomicLong update.
pub(super) fn on_statement_executed(e: &mut Engine, pool: u64, elapsed: i64) -> Result<(), Error> {
    for (name, delta) in [
        ("mTotalStatementsTime", elapsed),
        ("mTotalStatementsCount", 1),
    ] {
        let id = get(e, pool, name, ATOMIC)?;
        let old = e.atomic_long_value(id)?;
        if !e.atomic_long_compare_and_set(id, old, old.wrapping_add(delta))? {
            return Err(Error::InvalidJavaObject(
                "concurrent pool counter update".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{array_list, instances::Construction};
    pub(super) fn setup() -> (Engine, u64) {
        let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[
            "user.language=en".into()
        ]))
        .unwrap();
        let path = e.new_string(":memory:").unwrap();
        let config = e.new_sqlite_configuration(path, 0x2000_0000).unwrap();
        (e, config)
    }
    fn field(e: &Engine, pool: u64, name: &str, ty: &str) -> Value {
        e.java_instances.values[&pool].fields[&(OWNER.into(), name.into(), ty.into())].clone()
    }
    fn reference(e: &Engine, pool: u64, name: &str, ty: &str) -> u64 {
        let Value::Reference(value) = field(e, pool, name, ty) else {
            panic!()
        };
        assert_ne!(value, 0);
        value
    }
    #[test]
    fn memory_pool_owns_a_copy_and_closed_state() {
        let (mut e, source) = setup();
        let pool = e.new_sqlite_connection_pool(source).unwrap();
        assert_eq!(
            e.java_instances.values[&pool].construction,
            Construction::Complete
        );
        assert!(e.java_instances.values[&pool].finalizer.is_some());
        let copy = reference(&e, pool, "mConfiguration", CONFIG);
        assert_ne!(source, copy);
        assert!(e.sqlite_is_in_memory(copy).unwrap());
        assert_eq!(
            field(&e, pool, "mMaxConnectionPoolSize", "I"),
            Value::Int(1)
        );
        assert_eq!(field(&e, pool, "mDatabaseSeqNum", "J"), Value::Long(1));
        assert_eq!(field(&e, pool, "mIsOpen", "Z"), Value::Boolean(false));
        assert_eq!(field(&e, pool, "mNextConnectionId", "I"), Value::Int(0));
        let list = reference(&e, pool, "mAvailableNonPrimaryConnections", LIST);
        assert_eq!(array_list::contents(&e, list).unwrap(), Vec::<u64>::new());
        let time = reference(&e, pool, "mTotalStatementsTime", ATOMIC);
        let count = reference(&e, pool, "mTotalStatementsCount", ATOMIC);
        assert_ne!(time, count);
        assert_eq!(e.atomic_long_value(time).unwrap(), 0);
        assert_eq!(e.atomic_long_value(count).unwrap(), 0);
    }
    #[test]
    fn finite_idle_timeout_requires_background_looper() {
        let (mut e, source) = setup();
        assign(
            &mut e,
            source,
            config::OWNER,
            "idleConnectionTimeoutMs",
            "J",
            Value::Long(5000),
        )
        .unwrap();
        assert!(
            matches!(e.new_sqlite_connection_pool(source),Err(Error::JavaLinkingUnavailable(s)) if s.contains("BackgroundThread"))
        );
    }
    #[test]
    fn disk_wal_requires_real_framework_pool_size() {
        let (mut e, _) = setup();
        let path = e.new_string("/db").unwrap();
        let source = e.new_sqlite_configuration(path, 0x2000_0000).unwrap();
        assert!(e.new_sqlite_connection_pool(source).is_err());
        assert_eq!(
            e.java_instances.values[&source].fields[&(
                config::OWNER.into(),
                "shouldTruncateWalFile".into(),
                "Z".into()
            )],
            Value::Boolean(false)
        );
    }
    #[test]
    fn null_configuration_throws_before_allocating_a_pool() {
        let (mut e, _) = setup();
        let Err(Error::UncaughtJavaException { object }) = open(&mut e, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        assert!(!e.java_instances.values.values().any(|v| v.class == OWNER));
    }
    #[test]
    fn primary_failure_consumes_id_without_publishing_or_opening_guard() {
        let (mut e, source) = setup();
        e.configure_java_format_locale("US").unwrap();
        e.configure_clock(
            std::time::Duration::from_secs(8_000),
            std::time::Duration::from_millis(123),
        )
        .unwrap();
        e.configure_application_uid(10_000).unwrap();
        e.configure_build_debuggable(false).unwrap();
        e.configure_android_log("example", Some(4)).unwrap();
        e.configure_database_trace_enabled(false).unwrap();
        let failure = e.open_sqlite_connection_pool(source).unwrap_err();
        assert!(
            matches!(&failure,Error::JavaLinkingUnavailable(s) if s == "SQLiteConnection.nativeOpen"),
            "{failure:?}"
        );
        let pool = *e
            .java_instances
            .values
            .iter()
            .find(|(_, v)| v.class == OWNER)
            .unwrap()
            .0;
        assert_eq!(field(&e, pool, "mNextConnectionId", "I"), Value::Int(1));
        assert_eq!(
            field(&e, pool, "mAvailablePrimaryConnection", CONNECTION),
            Value::Reference(0)
        );
        assert_eq!(field(&e, pool, "mIsOpen", "Z"), Value::Boolean(false));
        let guard = reference(&e, pool, "mCloseGuard", GUARD);
        assert_eq!(
            e.java_instances.values[&guard].fields[&(
                "dalvik/system/CloseGuard".into(),
                "closerNameOrAllocationInfo".into(),
                "Ljava/lang/Object;".into()
            )],
            Value::Reference(0)
        );
    }

    #[test]
    #[ignore = "requires Android 36 resources.arsc"]
    fn wal_pool_sizes_follow_resources_and_only_the_copy_tracks_explicit_truncation() {
        let (mut e, _) = setup();
        e.java_methods.archive = crate::java::dex_file::sample_engine().java_methods.archive;
        e.mount_apk_snapshot("/guest/base.apk").unwrap();
        e.mount_read_only(b"/lib", []).unwrap();
        let (loader, dex) = e
            .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
            .unwrap();
        e.bind_apk_class_loader(loader, dex).unwrap();
        let file = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/android36-public-resources.arsc"
            )
            .into()
        });
        e.install_framework_resources(loader, &std::fs::read(file).unwrap())
            .unwrap();
        let path = e.new_string("/db").unwrap();
        e.properties
            .test_property("debug.sqlite.journalmode", "wAL")
            .unwrap();
        for (flags, size, truncate) in [
            (0, 4, false),
            (0x2000_0000, 4, true),
            (i32::MIN, 4, true),
            (1, 1, false),
        ] {
            let source = e.new_sqlite_configuration(path, flags).unwrap();
            let pool = e.new_sqlite_connection_pool(source).unwrap();
            let copy = reference(&e, pool, "mConfiguration", CONFIG);
            assert_eq!(
                field(&e, pool, "mMaxConnectionPoolSize", "I"),
                Value::Int(size)
            );
            // A property can select WAL for the journal and pool without
            // enabling the explicit WAL branch in resolveSyncMode().
            if flags == 0 {
                assert_eq!(
                    e.sqlite_resolve_sync_mode(copy).unwrap(),
                    e.sqlite_default_sync_mode().unwrap()
                );
                let wal = e.new_string("wAl").unwrap();
                assign(
                    &mut e,
                    copy,
                    config::OWNER,
                    "journalMode",
                    "Ljava/lang/String;",
                    Value::Reference(wal),
                )
                .unwrap();
                assert_eq!(
                    e.sqlite_resolve_sync_mode(copy).unwrap(),
                    e.sqlite_wal_sync_mode().unwrap()
                );
            } else if flags == 0x2000_0000 {
                assert_eq!(
                    e.sqlite_resolve_sync_mode(copy).unwrap(),
                    e.sqlite_wal_sync_mode().unwrap()
                );
            }
            for (id, expected) in [(source, false), (copy, truncate)] {
                assert_eq!(
                    e.java_instances.values[&id].fields[&(
                        config::OWNER.into(),
                        "shouldTruncateWalFile".into(),
                        "Z".into()
                    )],
                    Value::Boolean(expected)
                );
            }
        }
    }
}
