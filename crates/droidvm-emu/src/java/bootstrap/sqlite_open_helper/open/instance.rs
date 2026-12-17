//! Android 16 SQLiteDatabase.java:108–146,487–494,623–634. The supplier
//! captures this database but a session is not created during construction.
use super::{assign, construct, invalid, Engine, Error, Value, DATABASE, OPEN};
use crate::java::{
    bootstrap::{
        new_default,
        sqlite_database::{initialize_closable, CLOSABLE},
        streams::close_guard,
    },
    thread_local,
};

const DB: &str = "Landroid/database/sqlite/SQLiteDatabase;";
const SUPPLIER: &str = "android/database/sqlite/SQLiteDatabase$$VmSessionSupplier";
const LOCAL: &str = "Ljava/lang/ThreadLocal;";
const GUARD: &str = "Ldalvik/system/CloseGuard;";
const HANDLER: &str = "Landroid/database/DatabaseErrorHandler;";
const FACTORY: &str = "Landroid/database/sqlite/SQLiteDatabase$CursorFactory;";
const OBJECT: &str = "Ljava/lang/Object;";

fn param(e: &Engine, params: u64, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&params)
        .filter(|obj| obj.class == OPEN)
        .and_then(|obj| obj.fields.get(&(OPEN.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

pub(super) fn new(e: &mut Engine, _path: u64, params: u64) -> Result<u64, Error> {
    construct(e, &[CLOSABLE, DATABASE], |e, id, owner| {
        if owner == CLOSABLE {
            return initialize_closable(e, id);
        }
        init_fields(e, id, params)?;
        Err(Error::JavaLinkingUnavailable(
            "SQLiteDatabaseConfiguration.<init>".into(),
        ))
    })
}

fn init_fields(e: &mut Engine, id: u64, params: u64) -> Result<(), Error> {
    let supplier = construct(e, &[SUPPLIER], |e, capture, owner| {
        assign(e, capture, owner, "database", DB, Value::Reference(id))
    })?;
    let key = thread_local::with_initial(e, supplier)?;
    assign(
        e,
        id,
        DATABASE,
        "mThreadSession",
        LOCAL,
        Value::Reference(key),
    )?;
    let lock = new_default(e, DATABASE, OBJECT)?;
    assign(e, id, DATABASE, "mLock", OBJECT, Value::Reference(lock))?;
    let guard = close_guard::get(e)?;
    assign(
        e,
        id,
        DATABASE,
        "mCloseGuardLocked",
        GUARD,
        Value::Reference(guard),
    )?;
    assign(e, id, CLOSABLE, "mTrackClosure", "Z", Value::Boolean(true))?;
    let factory = param(e, params, "mCursorFactory", FACTORY)?;
    assign(e, id, DATABASE, "mCursorFactory", FACTORY, factory)?;
    let handler = match param(e, params, "mErrorHandler", HANDLER)? {
        Value::Reference(0) => Value::Reference(new_default(
            e,
            DATABASE,
            "Landroid/database/DefaultDatabaseErrorHandler;",
        )?),
        v @ Value::Reference(_) => v,
        _ => return Err(invalid()),
    };
    assign(e, id, DATABASE, "mErrorHandler", HANDLER, handler)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::concurrent_map::tests::fixture, instances, monitor};

    fn read(e: &Engine, id: u64, owner: &str, field: &str, ty: &str) -> Value {
        e.java_instances.values[&id].fields[&(owner.into(), field.into(), ty.into())].clone()
    }
    fn reference(e: &Engine, id: u64, owner: &str, field: &str, ty: &str) -> u64 {
        let Value::Reference(id) = read(e, id, owner, field, ty) else {
            panic!()
        };
        id
    }

    #[test]
    fn session_key_captures_each_database_without_opening_its_guard_or_pool() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        let mut handler = 0;
        let mut previous = 0;
        for _ in 0..2 {
            let params = construct(&mut e, &[OPEN], |e, id, owner| {
                assign(
                    e,
                    id,
                    owner,
                    "mErrorHandler",
                    HANDLER,
                    Value::Reference(handler),
                )
            })
            .unwrap();
            let db = instances::allocate(&mut e, DATABASE, DB).unwrap();
            initialize_closable(&mut e, db).unwrap();
            init_fields(&mut e, db, params).unwrap();
            let key = reference(&e, db, DATABASE, "mThreadSession", LOCAL);
            assert_ne!(key, previous);
            previous = key;
            let supplier = reference(
                &e,
                key,
                "java/lang/ThreadLocal$SuppliedThreadLocal",
                "supplier",
                "Ljava/util/function/Supplier;",
            );
            assert_eq!(reference(&e, supplier, SUPPLIER, "database", DB), db);
            assert!(monitor::unlocked(&e, reference(&e, db, DATABASE, "mLock", OBJECT)).unwrap());
            let guard = reference(&e, db, DATABASE, "mCloseGuardLocked", GUARD);
            assert_eq!(
                reference(
                    &e,
                    guard,
                    "dalvik/system/CloseGuard",
                    "closerNameOrAllocationInfo",
                    OBJECT
                ),
                0
            );
            assert_eq!(
                read(&e, db, CLOSABLE, "mReferenceCount", "I"),
                Value::Int(1)
            );
            assert_eq!(
                read(&e, db, CLOSABLE, "mTrackClosure", "Z"),
                Value::Boolean(true)
            );
            assert_eq!(
                reference(
                    &e,
                    db,
                    DATABASE,
                    "mConnectionPoolLocked",
                    "Landroid/database/sqlite/SQLiteConnectionPool;"
                ),
                0
            );
            let chosen = reference(&e, db, DATABASE, "mErrorHandler", HANDLER);
            if handler != 0 {
                assert_eq!(chosen, handler);
            }
            assert_eq!(
                e.java_instances.values[&chosen].class,
                "android/database/DefaultDatabaseErrorHandler"
            );
            handler = chosen;
        }
    }
}
