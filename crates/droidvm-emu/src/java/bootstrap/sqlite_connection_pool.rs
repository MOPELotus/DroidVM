//! Android 16 SQLiteConnectionPool.java:84–194,1077–1087.
use super::{new_default, sqlite_configuration as config, streams::close_guard};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{array_list, instances::Construction};
    fn setup() -> (Engine, u64) {
        let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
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
}
