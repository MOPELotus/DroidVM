//! Android 16 SQLiteConnection.java:1479–1484,1802–1812,1991–2035.
use super::super::EXCEPTION;
use super::{configuration, field, invalid, reference, wide, Engine, Error, Value, STRING};

// ICU \s uses Unicode White_Space. Only runs containing LF are replaced.
// Work on UTF-16 units to preserve isolated surrogates from Java strings.
fn append_sql(out: &mut Vec<u16>, sql: &[u16]) {
    let whitespace = |c: u16| char::from_u32(u32::from(c)).is_some_and(char::is_whitespace);
    let mut start = 0;
    while start < sql.len() {
        let mut end = start + 1;
        if whitespace(sql[start]) {
            while end < sql.len() && whitespace(sql[end]) {
                end += 1;
            }
        }
        let run = &sql[start..end];
        if run.contains(&10) {
            out.push(32);
        } else {
            out.extend_from_slice(run);
        }
        start = end;
    }
}

fn nullable(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let Value::Reference(v) = field(e, id, name, ty)? else {
        return Err(invalid(name));
    };
    Ok(v)
}

pub(super) fn write(
    e: &mut Engine,
    op: u64,
    elapsed: i64,
    config: u64,
    extra: Option<&[u16]>,
) -> Result<(), Error> {
    let kind = reference(e, op, "mKind", STRING)?;
    let mut text = crate::strings::contents(e, kind)?.to_vec();
    let exception = nullable(e, op, "mException", EXCEPTION)?;
    let status = if exception == 0 {
        "succeeded"
    } else {
        "failed"
    };
    text.extend(format!(" took {elapsed}ms - {status}").encode_utf16());
    let sql = nullable(e, op, "mSql", STRING)?;
    if sql != 0 {
        text.extend(", sql=\"".encode_utf16());
        append_sql(&mut text, &crate::strings::contents(e, sql)?);
        text.push(34);
    }
    super::super::arguments::describe(e, op, &mut text)?;
    let Value::Reference(path) = configuration::field(e, config, "path", STRING)? else {
        return Err(invalid("path"));
    };
    text.extend(", path=".encode_utf16());
    text.extend_from_slice(&crate::strings::contents(e, path)?);
    if exception != 0 {
        text.extend(", exception=\"".encode_utf16());
        let message = crate::java::constructors::throwable::message(e, exception)?;
        if message == 0 {
            text.extend("null".encode_utf16());
        } else {
            text.extend_from_slice(&crate::strings::contents(e, message)?);
        }
        text.push(34);
    }
    let number = wide(e, op, "mResultLong")?;
    if number != i64::MIN {
        text.extend(format!(", result={number}").encode_utf16());
    }
    let string = nullable(e, op, "mResultString", STRING)?;
    if string != 0 {
        text.extend(", result=\"".encode_utf16());
        text.extend_from_slice(&crate::strings::contents(e, string)?);
        text.push(34);
    }
    if let Some(detail) = extra {
        text.extend(", ".encode_utf16());
        text.extend_from_slice(detail);
    }
    super::emit(e, "d", &text)
}
