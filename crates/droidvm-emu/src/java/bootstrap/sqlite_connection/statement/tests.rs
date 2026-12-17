use super::*;
use crate::java::{constructors::lru_cache::OWNER as LRU, instances};
use sha2::{Digest, Sha256};

fn engine() -> (Engine, u64, u64, u64) {
    let mut e = super::super::tests::engine(4);
    let conn =
        instances::allocate(&mut e, OWNER, "Landroid/database/sqlite/SQLiteConnection;").unwrap();
    let pool = instances::allocate(&mut e, POOL_OWNER, POOL).unwrap();
    let cache = cache::new(&mut e, conn, 1).unwrap();
    assign(
        &mut e,
        conn,
        OWNER,
        "mPreparedStatementCache",
        CACHE,
        Value::Reference(cache),
    )
    .unwrap();
    assign(&mut e, conn, OWNER, "mPool", POOL, Value::Reference(pool)).unwrap();
    (e, conn, pool, cache)
}
#[test]
fn missing_backend_counts_preparation_attempts_before_native_failure() {
    let (mut e, conn, pool, cache) = engine();
    assign(
        &mut e,
        cache,
        cache::CACHE,
        "mDatabaseSeqNum",
        "J",
        Value::Long(7),
    )
    .unwrap();
    let sql = e.new_string("PRAGMA user_version").unwrap();
    assert!(acquire(&mut e, conn, sql).is_err());
    for field in ["mTotalPrepareStatements", "mTotalPrepareStatementCacheMiss"] {
        assert_eq!(objects::int(&e, pool, POOL_OWNER, field).unwrap(), 1);
    }
    assert_eq!(objects::int(&e, cache, LRU, "missCount").unwrap(), 1);
    assert_eq!(long(&e, cache, cache::CACHE, "mLastSeqNum").unwrap(), 7);
}
#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn guest_cache_reuses_valid_entries_and_defers_finalizing_busy_evictions() {
    let (mut e, conn, pool, cache) = engine();
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    let db = e
        .open_sqlite_file(b":memory:", 0x1000_0000, 0, 0)
        .unwrap()
        .unwrap();
    assign(
        &mut e,
        conn,
        OWNER,
        "mConnectionPtr",
        "J",
        Value::Long(db as i64),
    )
    .unwrap();
    let [a, b, c] = ["SELECT 1", "SELECT 1", "SELECT 2"].map(|s| e.new_string(s).unwrap());
    let first = acquire(&mut e, conn, a).unwrap();
    let first_ptr = ptr(&e, first).unwrap();
    assert_eq!(e.sqlite_long(db, first_ptr).unwrap(), 1);
    release(&mut e, conn, first).unwrap();
    assert_eq!(acquire(&mut e, conn, b).unwrap(), first);
    assert_eq!(ptr(&e, first).unwrap(), first_ptr);
    let nested = acquire(&mut e, conn, a).unwrap();
    assert_ne!(first, nested);
    assert!(!flag(&e, nested, PREPARED, "mInCache").unwrap());
    release(&mut e, conn, nested).unwrap();
    let next = acquire(&mut e, conn, c).unwrap();
    assert_eq!(next, nested);
    assert!(!flag(&e, first, PREPARED, "mInCache").unwrap());
    assert_eq!(e.sqlite_long(db, first_ptr).unwrap(), 1);
    release(&mut e, conn, first).unwrap();
    release(&mut e, conn, next).unwrap();
    assign(
        &mut e,
        cache,
        cache::CACHE,
        "mDatabaseSeqNum",
        "J",
        Value::Long(8),
    )
    .unwrap();
    let refreshed = acquire(&mut e, conn, c).unwrap();
    assert_eq!(long(&e, refreshed, PREPARED, "mSeqNum").unwrap(), 8);
    assert_eq!(e.sqlite_long(db, ptr(&e, refreshed).unwrap()).unwrap(), 2);
    release(&mut e, conn, refreshed).unwrap();
    assert_eq!(
        objects::int(&e, pool, POOL_OWNER, "mTotalPrepareStatements").unwrap(),
        5
    );
    assert_eq!(
        objects::int(&e, pool, POOL_OWNER, "mTotalPrepareStatementCacheMiss").unwrap(),
        4
    );
    for (name, count) in [
        ("hitCount", 3),
        ("missCount", 2),
        ("putCount", 3),
        ("evictionCount", 1),
        ("size", 1),
    ] {
        assert_eq!(objects::int(&e, cache, LRU, name).unwrap(), count);
    }
    lru::remove(&mut e, conn, cache, c).unwrap();
    e.close_sqlite_file(db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn guest_execute_binds_metadata_and_releases_after_arity_exception() {
    let (mut e, conn, db) = super::super::pragma::tests::opened(":memory:", 0x1000_0000);
    let cache = cache_id(&e, conn).unwrap();
    let [create, insert, select, locale] = [
        "CREATE TABLE android_metadata(locale TEXT)",
        "INSERT INTO android_metadata(locale) VALUES(?)",
        "SELECT locale FROM android_metadata",
        "zh_汉😀",
    ]
    .map(|s| e.new_string(s).unwrap());
    execute(&mut e, conn, create).unwrap();
    let Err(Error::UncaughtJavaException { object }) = execute(&mut e, conn, insert) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::SQLITE_BIND
    );
    let (stmt, _) = lru::get(&mut e, cache, insert).unwrap();
    assert!(!flag(&e, stmt, PREPARED, "mInUse").unwrap());
    execute_with_string(&mut e, conn, insert, locale).unwrap();
    let result = execute_for_string(&mut e, conn, select).unwrap();
    assert_eq!(
        crate::strings::contents(&e, result).unwrap(),
        crate::strings::contents(&e, locale).unwrap()
    );
    for sql in [insert, select] {
        lru::remove(&mut e, conn, cache, sql).unwrap();
    }
    e.close_sqlite_file(db).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn statement_failures_preserve_extended_codes_and_release_cached_statements() {
    let (mut e, conn, _) = super::super::pragma::tests::opened(":memory:", 0x1000_0000);
    let [create, insert, bad, empty, query] = [
        "CREATE TABLE t(a TEXT UNIQUE)",
        "INSERT INTO t VALUES('a')",
        "SELECT * FROM missing",
        "SELECT a FROM t WHERE 0",
        "SELECT a FROM t",
    ]
    .map(|sql| e.new_string(sql).unwrap());
    execute(&mut e, conn, create).unwrap();
    execute(&mut e, conn, insert).unwrap();
    for (sql, class, part) in [
        (
            insert,
            "SQLiteConstraintException",
            "2067 SQLITE_CONSTRAINT_UNIQUE",
        ),
        (
            bad,
            "SQLiteException",
            ", while compiling: SELECT * FROM missing",
        ),
        (empty, "SQLiteDoneException", ""),
        (query, "SQLiteException", "rawQuery methods only."),
    ] {
        let err = if sql == empty {
            execute_for_string(&mut e, conn, sql).unwrap_err()
        } else {
            execute(&mut e, conn, sql).unwrap_err()
        };
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        let obj = &e.java_instances.values[&object];
        assert_eq!(obj.class, format!("android/database/sqlite/{class}"));
        let Value::Reference(msg) = obj.fields[&(
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            STRING.into(),
        )] else {
            panic!()
        };
        if part.is_empty() {
            assert_eq!(msg, 0);
        } else {
            let text = String::from_utf16(&crate::strings::contents(&e, msg).unwrap()).unwrap();
            assert!(text.contains(part), "{text}");
        }
    }
    let count = e.new_string("SELECT count(*) FROM t").unwrap();
    assert_eq!(execute_for_long(&mut e, conn, count).unwrap(), 1);
    super::super::close(&mut e, conn).unwrap();
}
