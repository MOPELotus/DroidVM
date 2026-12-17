//! Android 16 LruCache.java:119–155,175–245, SQLiteConnection.java:1554–1582.
//! The cache uses default `create()` and `sizeOf()`, with one entry per SQL string.
use super::{
    assign, cache, finalize,
    objects::{flag, increment, int, long, mark, reference, PREPARED},
    synchronized, Engine, Error, Value,
};
use crate::java::{bootstrap::hash_map, constructors::lru_cache::OWNER as LRU};

fn map(e: &Engine, id: u64) -> Result<u64, Error> {
    reference(e, id, LRU, "map", "Ljava/util/LinkedHashMap;")
}
pub(super) fn save_sequence(e: &mut Engine, id: u64) -> Result<i64, Error> {
    let seq = long(e, id, cache::CACHE, "mDatabaseSeqNum")?;
    assign(e, id, cache::CACHE, "mLastSeqNum", "J", Value::Long(seq))?;
    Ok(seq)
}
pub(super) fn get(e: &mut Engine, id: u64, sql: u64) -> Result<(u64, i64), Error> {
    synchronized(e, id, |e| {
        let seq = save_sequence(e, id)?;
        let stmt = hash_map::access(e, map(e, id)?, sql, None)?;
        increment(
            e,
            id,
            LRU,
            if stmt == 0 { "missCount" } else { "hitCount" },
            1,
        )?;
        Ok((stmt, seq))
    })
}
fn removed(e: &mut Engine, conn: u64, stmt: u64) -> Result<(), Error> {
    if stmt != 0 {
        mark(e, stmt, "mInCache", false)?;
        if !flag(e, stmt, PREPARED, "mInUse")? {
            finalize(e, conn, stmt)?;
        }
    }
    Ok(())
}
pub(super) fn remove(e: &mut Engine, conn: u64, id: u64, sql: u64) -> Result<(), Error> {
    let old = synchronized(e, id, |e| {
        let old = hash_map::remove(e, map(e, id)?, sql)?;
        if old != 0 {
            increment(e, id, LRU, "size", -1)?;
        }
        Ok(old)
    })?;
    removed(e, conn, old)
}
fn evict(e: &mut Engine, id: u64, limit: i32) -> Result<u64, Error> {
    let size = int(e, id, LRU, "size")?;
    if size < 0 {
        return Err(Error::InvalidJavaField("LruCache.size".into()));
    }
    if size <= limit || size == 0 {
        return Ok(0);
    }
    let map = map(e, id)?;
    let head = reference(
        e,
        map,
        "java/util/LinkedHashMap",
        "head",
        "Ljava/util/LinkedHashMap$Entry;",
    )?;
    let sql = reference(
        e,
        head,
        "java/util/HashMap$Node",
        "key",
        "Ljava/lang/Object;",
    )?;
    let old = hash_map::remove(e, map, sql)?;
    if old == 0 {
        return Err(Error::InvalidJavaField("LruCache.size".into()));
    }
    increment(e, id, LRU, "size", -1)?;
    increment(e, id, LRU, "evictionCount", 1)?;
    Ok(old)
}
pub(super) fn put(e: &mut Engine, conn: u64, id: u64, sql: u64, stmt: u64) -> Result<(), Error> {
    let old = synchronized(e, id, |e| {
        increment(e, id, LRU, "putCount", 1)?;
        increment(e, id, LRU, "size", 1)?;
        let old = hash_map::access(e, map(e, id)?, sql, Some(stmt))?;
        if old != 0 {
            increment(e, id, LRU, "size", -1)?;
        }
        Ok(old)
    })?;
    removed(e, conn, old)?;
    trim(e, conn, id, int(e, id, LRU, "maxSize")?)?;
    mark(e, stmt, "mInCache", true)
}

// Android 16 LruCache.java:198–224,315–317. This cache has unit-sized
// entries. Removing the last entry leaves the access-ordered map empty.
pub(super) fn trim(e: &mut Engine, conn: u64, id: u64, limit: i32) -> Result<(), Error> {
    loop {
        let old = synchronized(e, id, |e| evict(e, id, limit))?;
        if old == 0 {
            return Ok(());
        }
        removed(e, conn, old)?;
    }
}
