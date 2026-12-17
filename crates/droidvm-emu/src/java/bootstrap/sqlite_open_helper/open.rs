//! Android 16 SQLiteDatabase.java:1022–1036,1230–1233,3085–3113,3175–3178.
//! SQLiteDatabaseConfiguration.java:52 (SHA-256
//! 96a7fcb31d204735e6c1a0b729f5eba2d767605d49b7837de9cbee42bcde3ce3).
use super::{
    assign, build, construct, invalid, throwable, Engine, Error, Value, BUILDER, MEMBERS, OPEN,
};
use crate::java::{
    bootstrap::{sqlite_connection_pool, streams::close_guard, weak_map},
    classes, file, monitor,
};
mod instance;

const NULL_FILE: &str = "Attempt to invoke virtual method 'java.lang.String java.io.File.getPath()' on a null object reference";
const DATABASE: &str = "android/database/sqlite/SQLiteDatabase";

pub(in crate::java) fn database(
    e: &mut Engine,
    file: Option<u64>,
    params: u64,
) -> Result<u64, Error> {
    let (path, params) = prepare(e, file, params)?;
    let db = instance::new(e, path, params)?;
    open_inner(e, db)?;
    Ok(db)
}

fn member(e: &Engine, db: u64, field: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&db)
        .and_then(|obj| obj.fields.get(&(DATABASE.into(), field.into(), ty.into())))
    {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(invalid()),
    }
}

// SQLiteDatabase.java:1168–1197. The guard and registry are published only
// after primary connection creation. A linking failure is not an SQLException.
fn open_inner(e: &mut Engine, db: u64) -> Result<(), Error> {
    const POOL: &str = "Landroid/database/sqlite/SQLiteConnectionPool;";
    let lock = member(e, db, "mLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let config = member(
            e,
            db,
            "mConfigurationLocked",
            "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
        )?;
        let pool = sqlite_connection_pool::open(e, config)?;
        assign(
            e,
            db,
            DATABASE,
            "mConnectionPoolLocked",
            POOL,
            Value::Reference(pool),
        )?;
        let guard = member(e, db, "mCloseGuardLocked", "Ldalvik/system/CloseGuard;")?;
        let closer = e.intern_utf16_string(&"close".encode_utf16().collect::<Vec<_>>())?;
        close_guard::open(e, guard, closer)
    })?;
    let Value::Reference(map) = e.java_methods.classes[DATABASE].fields
        [&("sActiveDatabases".into(), "Ljava/util/WeakHashMap;".into())]
    else {
        return Err(invalid());
    };
    monitor::synchronized(e, map, |e| weak_map::insert_fresh(e, map, db, 0))
}

fn prepare(e: &mut Engine, file: Option<u64>, params: u64) -> Result<(u64, u64), Error> {
    classes::initialize_engine(e, DATABASE, e.current_tid)?;
    match file {
        Some(0) => Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, NULL_FILE)?,
        }),
        Some(id) => {
            if e.java_instances
                .values
                .get(&id)
                .is_none_or(|obj| obj.class != "java/io/File")
            {
                return Err(Error::JavaLinkingUnavailable(
                    "overridden File.getPath()".into(),
                ));
            }
            Ok((file::path(e, id)?, params))
        }
        None => {
            let path = e.intern_utf16_string(&":memory:".encode_utf16().collect::<Vec<_>>())?;
            let builder = construct(e, &[BUILDER], |e, id, owner| {
                for (name, ty) in MEMBERS {
                    let original = e
                        .java_instances
                        .values
                        .get(&params)
                        .and_then(|obj| obj.fields.get(&(OPEN.into(), name.into(), ty.into())))
                        .ok_or_else(invalid)?;
                    let value = match (name, original) {
                        ("mOpenFlags", Value::Int(flags)) => Value::Int(flags | 0x1000_0000),
                        // Builder(OpenParams) does not copy the timeout.
                        ("mIdleConnectionTimeout", _) => Value::Long(-1),
                        _ => original.clone(),
                    };
                    assign(e, id, owner, name, ty, value)?;
                }
                Ok(())
            })?;
            Ok((path, build(e, builder)?))
        }
    }
}

#[cfg(test)]
pub(in crate::java) fn configure_test(e: &mut Engine) {
    e.configure_java_format_locale("US").unwrap();
    e.configure_clock(
        std::time::Duration::from_secs(1_700_000_000),
        std::time::Duration::from_secs(1),
    )
    .unwrap();
    e.configure_android_log("example", Some(4)).unwrap();
    e.configure_database_trace_enabled(false).unwrap();
    e.configure_hardware_timeout(None).unwrap();
    e.configure_debug_store_enabled(false).unwrap();
    e.configure_application_uid(10_000).unwrap();
    e.configure_build_debuggable(false).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[
        "user.language=en".into()
    ]))
    .unwrap();
    e.configure_ipc_cache_flags(crate::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{application::context_fixture, instances};

    #[test]
    fn disk_takes_original_params_while_memory_rebuilds_with_create_and_default_timeout() {
        let (mut e, ..) = context_fixture();
        let builder = construct(&mut e, &[BUILDER], |e, id, owner| {
            assign(e, id, owner, "mOpenFlags", "I", Value::Int(16))?;
            assign(
                e,
                id,
                owner,
                "mIdleConnectionTimeout",
                "J",
                Value::Long(555),
            )
        })
        .unwrap();
        let original = build(&mut e, builder).unwrap();
        let disk = instances::allocate(&mut e, DATABASE, "Ljava/io/File;").unwrap();
        let path = e.new_string("/guest/store.db").unwrap();
        file::initialize(&mut e, disk, path).unwrap();
        assert_eq!(
            prepare(&mut e, Some(disk), original).unwrap(),
            (file::path(&e, disk).unwrap(), original)
        );
        let (memory, copy) = prepare(&mut e, None, original).unwrap();
        assert_ne!(copy, original);
        assert_eq!(
            memory,
            e.intern_utf16_string(&":memory:".encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
        for (id, flags, timeout) in [(original, 16, 555), (copy, 0x1000_0010, -1)] {
            let fields = &e.java_instances.values[&id].fields;
            assert_eq!(
                fields[&(OPEN.into(), "mOpenFlags".into(), "I".into())],
                Value::Int(flags)
            );
            assert_eq!(
                fields[&(OPEN.into(), "mIdleConnectionTimeout".into(), "J".into())],
                Value::Long(timeout)
            );
        }
        assert!(matches!(
            prepare(&mut e, Some(0), original),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}

#[cfg(test)]
mod publication;
