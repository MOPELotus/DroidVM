//! Android 16 SQLiteProgram.java:32–115,191–195,209–212.
//! SQLiteStatement.java:31–35,64–75,107–118. Calls from `SQLiteDatabase`
//! with no cancellation signal.
use super::{
    class_value::store,
    sqlite_database::{
        acquire_reference, initialize_closable, release_count, track_closure, CLOSABLE,
    },
    sqlite_session,
};
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine, Error};

const PROGRAM: &str = "android/database/sqlite/SQLiteProgram";
const STATEMENT: &str = "android/database/sqlite/SQLiteStatement";
const INFO: &str = "android/database/sqlite/SQLiteStatementInfo";
const DB: &str = "Landroid/database/sqlite/SQLiteDatabase;";
const STRINGS: &str = "[Ljava/lang/String;";
const STRING: &str = "Ljava/lang/String;";
const OBJECTS: &str = "[Ljava/lang/Object;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let empty = arrays::allocate(e, PROGRAM, STRINGS, 0)?;
    store(
        e,
        PROGRAM,
        "EMPTY_STRING_ARRAY",
        STRINGS,
        Operand::Reference(empty),
    )
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid SQLite statement state".into())
}

fn check(e: &Engine, id: u64, class: &str) -> Result<(), Error> {
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == class && v.construction == Construction::Complete)
    {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn trim(e: &mut Engine, id: u64) -> Result<u64, Error> {
    if id == 0 {
        const NULL_SQL: &str = "Attempt to invoke virtual method 'java.lang.String java.lang.String.trim()' on a null object reference";
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, NULL_SQL)?,
        });
    }
    let text = strings::contents(e, id)?;
    let start = text.iter().position(|&c| c > 32).unwrap_or(text.len());
    let end = text.iter().rposition(|&c| c > 32).map_or(start, |i| i + 1);
    if start == 0 && end == text.len() {
        return Ok(id);
    }
    if start == end {
        return e.intern_utf16_string(&[]);
    }
    e.new_utf16_string(&text[start..end])
}

// SQLiteProgram assumes only SELECT can use a read-only connection to
// prepare. Execution uses the actual readOnly bit returned by SQLite.
fn prepare(e: &mut Engine, db: u64, sql: u64) -> Result<(bool, u64, i32), Error> {
    let kind = e.sqlite_statement_type(sql)?;
    if matches!(kind, 4..=6) {
        let Some(&Value::Reference(empty)) = e.java_methods.classes[PROGRAM]
            .fields
            .get(&("EMPTY_STRING_ARRAY".into(), STRINGS.into()))
        else {
            return Err(invalid());
        };
        return Ok((false, empty, 0));
    }
    let info = sqlite_session::prepare(e, db, sql, kind == 1)?;
    check(e, info, INFO)?;
    let fields = &e.java_instances.values[&info].fields;
    let field = |name: &str, ty: &str| fields.get(&(INFO.into(), name.into(), ty.into()));
    match (
        field("readOnly", "Z"),
        field("columnNames", STRINGS),
        field("numParameters", "I"),
    ) {
        (Some(&Value::Boolean(read)), Some(&Value::Reference(columns)), Some(&Value::Int(n)))
            if n >= 0 && arrays::descriptor(e, columns) == Some(STRINGS) =>
        {
            Ok((read, columns, n))
        }
        _ => Err(invalid()),
    }
}

pub(super) fn new(e: &mut Engine, db: u64, sql: u64) -> Result<u64, Error> {
    new_with_args(e, db, sql, 0)
}

pub(super) fn new_with_args(e: &mut Engine, db: u64, sql: u64, input: u64) -> Result<u64, Error> {
    program(e, db, sql, STATEMENT, input)
}

// SQLiteProgram owns the array, but shares each supplied reference. Unbound
// slots retain Java's default null value and are sent to SQLite as NULL.
fn bind_args(e: &mut Engine, input: u64, n: i32) -> Result<u64, Error> {
    let supplied = if input == 0 {
        0
    } else {
        if !crate::java::assignability::reference(e, input, OBJECTS)? {
            return Err(invalid());
        }
        arrays::length(e, input)? as i32
    };
    if supplied > n {
        let message = format!("Too many bind arguments.  {supplied} arguments were provided but the statement needs {n} arguments.");
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, &message)?,
        });
    }
    if n == 0 {
        return Ok(0);
    }
    let args = arrays::allocate(e, PROGRAM, OBJECTS, n)?;
    for i in 0..supplied {
        let value = arrays::get_reference(e, input, i)?;
        arrays::put_reference(e, args, i, value)?;
    }
    Ok(args)
}

fn program(e: &mut Engine, db: u64, sql: u64, leaf: &str, input: u64) -> Result<u64, Error> {
    check(e, db, "android/database/sqlite/SQLiteDatabase")?;
    construct(e, &[CLOSABLE, PROGRAM, leaf], |e, id, owner| {
        if owner == CLOSABLE {
            return initialize_closable(e, id);
        }
        if owner == leaf {
            return Ok(());
        }
        assign(e, id, PROGRAM, "mDatabase", DB, Value::Reference(db))?;
        let sql = trim(e, sql)?;
        assign(e, id, PROGRAM, "mSql", STRING, Value::Reference(sql))?;
        let (read, columns, n) = prepare(e, db, sql)?;
        assign(e, id, PROGRAM, "mReadOnly", "Z", Value::Boolean(read))?;
        assign(
            e,
            id,
            PROGRAM,
            "mColumnNames",
            STRINGS,
            Value::Reference(columns),
        )?;
        assign(e, id, PROGRAM, "mNumParameters", "I", Value::Int(n))?;
        let args = bind_args(e, input, n)?;
        assign(e, id, PROGRAM, "mBindArgs", OBJECTS, Value::Reference(args))
    })
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match e.java_instances.values[&id]
        .fields
        .get(&(PROGRAM.into(), name.into(), ty.into()))
    {
        Some(&Value::Reference(v)) => Ok(v),
        _ => Err(invalid()),
    }
}

fn release(e: &mut Engine, id: u64) -> Result<(), Error> {
    if release_count(e, id)? {
        let args = reference(e, id, "mBindArgs", OBJECTS)?;
        if args != 0 {
            for i in 0..arrays::length(e, args)? {
                arrays::put_reference(e, args, i as i32, 0)?;
            }
        }
    }
    Ok(())
}

pub(super) fn close(e: &mut Engine, id: u64) -> Result<(), Error> {
    check(e, id, STATEMENT)?;
    release(e, id)?;
    track_closure(e, id)
}

fn with_reference<T>(
    e: &mut Engine,
    id: u64,
    run: impl FnOnce(&mut Engine, u64, u64, bool) -> Result<T, Error>,
) -> Result<T, Error> {
    with_program(e, id, STATEMENT, |e, db, sql, read, args| {
        if args != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "SQLiteStatement execution with bind arguments".into(),
            ));
        }
        run(e, db, sql, read)
    })
}

fn with_program<T>(
    e: &mut Engine,
    id: u64,
    leaf: &str,
    run: impl FnOnce(&mut Engine, u64, u64, bool, u64) -> Result<T, Error>,
) -> Result<T, Error> {
    check(e, id, leaf)?;
    acquire_reference(e, id)?;
    let result = (|| {
        let db = reference(e, id, "mDatabase", DB)?;
        let sql = reference(e, id, "mSql", STRING)?;
        let Value::Boolean(read) =
            e.java_instances.values[&id].fields[&(PROGRAM.into(), "mReadOnly".into(), "Z".into())]
        else {
            return Err(invalid());
        };
        let args = reference(e, id, "mBindArgs", OBJECTS)?;
        let result = run(e, db, sql, read, args);
        if let Err(Error::UncaughtJavaException { object }) = &result {
            if e.java_instances.values.get(object).is_some_and(|v| {
                v.class == "android/database/sqlite/SQLiteDatabaseCorruptException"
            }) {
                return Err(Error::JavaLinkingUnavailable(
                    "SQLiteDatabase.onCorruption".into(),
                ));
            }
        }
        result
    })();
    release(e, id)?;
    result
}

pub(super) fn simple_query_for_long(e: &mut Engine, id: u64) -> Result<i64, Error> {
    with_reference(e, id, sqlite_session::execute_for_long)
}

pub(super) fn execute_update_delete(e: &mut Engine, id: u64) -> Result<i32, Error> {
    with_program(
        e,
        id,
        STATEMENT,
        sqlite_session::execute_for_changed_row_count,
    )
}

pub(super) mod query;
#[cfg(test)]
mod tests;
