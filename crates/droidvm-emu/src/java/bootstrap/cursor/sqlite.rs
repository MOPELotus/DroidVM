//! Android 16 SQLiteDatabase.java:1780–1784,1843–1856,
//! SQLiteDirectCursorDriver.java:37–62 and SQLiteCursor.java:96–108.
use super::{assign, construct, initialize_abstract, Engine, Error, Value, BASE};
use crate::java::bootstrap::{sqlite_database, sqlite_statement::query, weak_map};

const CURSOR: &str = "android/database/sqlite/SQLiteCursor";
const DRIVER: &str = "android/database/sqlite/SQLiteDirectCursorDriver";
const WINDOWED: &str = "android/database/AbstractWindowedCursor";
const QUERY: &str = "Landroid/database/sqlite/SQLiteQuery;";
const STRING: &str = "Ljava/lang/String;";
const STRINGS: &str = "[Ljava/lang/String;";
const FACTORY: &str = "Landroid/database/sqlite/SQLiteDatabase$CursorFactory;";

pub(in crate::java) fn raw_query(
    e: &mut Engine,
    db: u64,
    sql: u64,
    args: u64,
) -> Result<u64, Error> {
    sqlite_database::acquire_reference(e, db)?;
    let result = direct(e, db, sql, args);
    sqlite_database::release_reference(e, db)?;
    result
}

fn direct(e: &mut Engine, db: u64, sql: u64, args: u64) -> Result<u64, Error> {
    let driver = construct(e, &[DRIVER], |e, id, owner| {
        assign(
            e,
            id,
            owner,
            "mDatabase",
            "Landroid/database/sqlite/SQLiteDatabase;",
            Value::Reference(db),
        )?;
        assign(e, id, owner, "mSql", STRING, Value::Reference(sql))
    })?;
    let factory = weak_map::get(e, db, "mCursorFactory", FACTORY)?;
    let query = query::new(e, db, sql)?;
    let result = query::bind(e, query, args).and_then(|()| {
        if factory != Value::Reference(0) {
            return Err(Error::JavaLinkingUnavailable(
                "custom SQLiteDatabase.CursorFactory".into(),
            ));
        }
        cursor(e, driver, query)
    });
    if result.is_err() {
        query::close(e, query)?;
        return result;
    }
    assign(e, driver, DRIVER, "mQuery", QUERY, Value::Reference(query))?;
    result
}

fn cursor(e: &mut Engine, driver: u64, query: u64) -> Result<u64, Error> {
    construct(e, &[BASE, WINDOWED, CURSOR], |e, id, owner| {
        if owner == BASE {
            return initialize_abstract(e, id);
        }
        if owner == WINDOWED {
            return Ok(());
        }
        assign(e, id, CURSOR, "mCount", "I", Value::Int(-1))?;
        assign(
            e,
            id,
            CURSOR,
            "mDriver",
            "Landroid/database/sqlite/SQLiteCursorDriver;",
            Value::Reference(driver),
        )?;
        assign(e, id, CURSOR, "mQuery", QUERY, Value::Reference(query))?;
        let columns = query::columns(e, query)?;
        assign(
            e,
            id,
            CURSOR,
            "mColumns",
            STRINGS,
            Value::Reference(columns),
        )
    })
}

mod dispatch;
mod movement;
pub(in crate::java) use dispatch::{definitions, invoke};
