//! SQLiteQuery.java:36–83 and SQLiteProgram.java:166–170,201–221.
use super::{
    arrays, check, invalid, program, reference, release, sqlite_session, throwable, track_closure,
    with_program, Engine, Error, DB, OBJECTS, STRINGS,
};
use crate::java::bootstrap::cursor_window;

const QUERY: &str = "android/database/sqlite/SQLiteQuery";

pub(in crate::java::bootstrap) fn new(e: &mut Engine, db: u64, sql: u64) -> Result<u64, Error> {
    program(e, db, sql, QUERY)
}

pub(in crate::java::bootstrap) fn columns(e: &Engine, query: u64) -> Result<u64, Error> {
    reference(e, query, "mColumnNames", STRINGS)
}

pub(in crate::java::bootstrap) fn database(e: &Engine, query: u64) -> Result<u64, Error> {
    reference(e, query, "mDatabase", DB)
}

pub(in crate::java::bootstrap) fn close(e: &mut Engine, query: u64) -> Result<(), Error> {
    check(e, query, QUERY)?;
    release(e, query)?;
    track_closure(e, query)
}

pub(in crate::java::bootstrap) fn bind(
    e: &mut Engine,
    query: u64,
    input: u64,
) -> Result<(), Error> {
    if input == 0 {
        return Ok(());
    }
    if arrays::descriptor(e, input) != Some(STRINGS) {
        return Err(invalid());
    }
    let args = reference(e, query, "mBindArgs", OBJECTS)?;
    let n = if args == 0 {
        0
    } else {
        arrays::length(e, args)?
    };
    for i in (1..=arrays::length(e, input)?).rev() {
        let index = (i - 1) as i32;
        let value = arrays::get_reference(e, input, index)?;
        let problem = if value == 0 {
            format!("the bind value at index {i} is null")
        } else if i > n {
            format!("Cannot bind argument at index {i} because the index is out of range.  The statement has {n} parameters.")
        } else {
            arrays::put_reference(e, args, index, value)?;
            continue;
        };
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, &problem)?,
        });
    }
    Ok(())
}

pub(in crate::java::bootstrap) fn fill(
    e: &mut Engine,
    query: u64,
    request: sqlite_session::WindowRequest,
) -> Result<i32, Error> {
    with_program(e, query, QUERY, |e, db, sql, read, args| {
        let window = request.id;
        cursor_window::acquire_reference(e, window)?;
        let result = sqlite_session::execute_for_cursor_window(e, db, sql, args, read, request);
        cursor_window::release_reference(e, window)?;
        result
    })
}
