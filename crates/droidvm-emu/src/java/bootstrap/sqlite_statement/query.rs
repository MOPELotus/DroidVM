//! SQLiteQuery.java:36–83 and SQLiteProgram.java:166–170,201–221.
use super::{
    arrays, check, invalid, program, reference, release, sqlite_session, throwable, track_closure,
    with_program, Engine, Error, DB, OBJECTS, STRINGS,
};
use crate::java::bootstrap::cursor_window;

const QUERY: &str = "android/database/sqlite/SQLiteQuery";

pub(in crate::java::bootstrap) fn new(e: &mut Engine, db: u64, sql: u64) -> Result<u64, Error> {
    program(e, db, sql, QUERY, 0)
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
        let result = sqlite_session::execute_for_cursor_window(e, db, sql, args, read, request)
            .or_else(|error| log_failure(e, sql, error));
        cursor_window::release_reference(e, window)?;
        result
    })
}

// SQLiteQuery.java:66–73. Corruption runs the database handler instead.
fn log_failure(e: &mut Engine, sql: u64, error: Error) -> Result<i32, Error> {
    use crate::java::{assignability, bootstrap::log, classes};
    let Error::UncaughtJavaException { object } = error else {
        return Err(error);
    };
    if assignability::reference(e, object, "Landroid/database/sqlite/SQLiteException;")?
        && !assignability::reference(
            e,
            object,
            "Landroid/database/sqlite/SQLiteDatabaseCorruptException;",
        )?
    {
        let msg = throwable::message(e, object)?;
        let mut text: Vec<u16> = "exception: ".encode_utf16().collect();
        if msg == 0 {
            text.extend("null".encode_utf16());
        } else {
            text.extend_from_slice(&crate::strings::contents(e, msg)?);
        }
        text.extend("; query: ".encode_utf16());
        text.extend_from_slice(&crate::strings::contents(e, sql)?);
        let message = e.new_utf16_string(&text)?;
        let tag = e.new_string("SQLiteQuery")?;
        classes::initialize_engine(e, log::OWNER, e.current_tid)?;
        log::invoke(e, "e", tag, message, None)?;
    }
    Err(error)
}
