//! Android 16 SQLiteCursor.java:166–197, AbstractCursor.java:363–381.
//! The SQLite implementation uses exact String keys. Last duplicate wins.
use super::{arrays, mv, throwable, Engine, Error, CURSOR, STRINGS};
use crate::java::{
    bootstrap::{hash_map, log, value_of},
    boxed, classes,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::strings;

const MAP: &str = "java/util/HashMap";
const TYPE: &str = "Ljava/util/Map;";
const CACHE: &str = "mColumnNameMap";

pub(super) fn name(e: &mut Engine, columns: u64, index: i32) -> Result<u64, Error> {
    let len = arrays::length(e, columns)?;
    if index < 0 || index as usize >= len {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/lang/ArrayIndexOutOfBoundsException",
                throwable::Message::Text(&format!("length={len}; index={index}")),
            )?,
        });
    }
    arrays::get_reference(e, columns, index)
}

// HashMap.java:376–381,444–455. The source array length is nonnegative.
fn build(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let columns = mv::reference(e, id, CURSOR, "mColumns", STRINGS)?;
    let count = arrays::length(e, columns)?;
    let capacity = count.min(1 << 30).next_power_of_two() as i32;
    let map = construct(e, &["java/util/AbstractMap", MAP], |e, map, owner| {
        if owner == MAP {
            assign(
                e,
                map,
                owner,
                "loadFactor",
                "F",
                Value::FloatBits(1_f32.to_bits()),
            )?;
            assign(e, map, owner, "threshold", "I", Value::Int(capacity))?;
        }
        Ok(())
    })?;
    for index in 0..count as i32 {
        let key = arrays::get_reference(e, columns, index)?;
        classes::initialize_engine(e, "java/lang/Integer", e.current_tid)?;
        let value = value_of(e, index)?;
        hash_map::access(e, map, key, Some(value))?;
    }
    assign(e, id, CURSOR, CACHE, TYPE, Value::Reference(map))?;
    Ok(map)
}

fn key(e: &mut Engine, name: u64) -> Result<u64, Error> {
    if name == 0 {
        return Err(Error::UncaughtJavaException{object:throwable::null_with_message(e,"Attempt to invoke virtual method 'int java.lang.String.lastIndexOf(int)' on a null object reference")?});
    }
    let text = strings::contents(e, name)?;
    let Some(dot) = text.iter().rposition(|&v| v == u16::from(b'.')) else {
        return Ok(name);
    };
    let ex = throwable::from_reference(e, "java/lang/Exception", 0)?;
    let tag = e.intern_utf16_string(&"SQLiteCursor".encode_utf16().collect::<Vec<_>>())?;
    let mut message = "requesting column name with table name -- "
        .encode_utf16()
        .collect::<Vec<_>>();
    message.extend_from_slice(&text);
    let msg = e.new_utf16_string(&message)?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::invoke(e, "e", tag, msg, Some(ex))?;
    e.new_utf16_string(&text[dot + 1..])
}

fn append(e: &Engine, text: &mut Vec<u16>, name: u64) -> Result<(), Error> {
    if name == 0 {
        text.extend("null".encode_utf16());
    } else {
        text.extend_from_slice(&strings::contents(e, name)?);
    }
    Ok(())
}

fn missing(e: &mut Engine, id: u64, name: u64) -> Result<Error, Error> {
    let columns = mv::reference(e, id, CURSOR, "mColumns", STRINGS)?;
    let mut text = "column '".encode_utf16().collect::<Vec<_>>();
    append(e, &mut text, name)?;
    text.extend("' does not exist. Available columns: [".encode_utf16());
    for i in 0..arrays::length(e, columns)? as i32 {
        if i > 0 {
            text.extend(", ".encode_utf16());
        }
        append(e, &mut text, arrays::get_reference(e, columns, i)?)?;
    }
    text.push(u16::from(b']'));
    let msg = e.new_utf16_string(&text)?;
    Ok(Error::UncaughtJavaException {
        object: throwable::from_reference(e, "java/lang/IllegalArgumentException", msg)?,
    })
}

pub(super) fn index(e: &mut Engine, id: u64, name: u64, required: bool) -> Result<i32, Error> {
    let map = match mv::reference(e, id, CURSOR, CACHE, TYPE)? {
        0 => build(e, id)?,
        map => map,
    };
    let key = key(e, name)?;
    let value = hash_map::access(e, map, key, None)?;
    if value != 0 {
        return boxed::int_value(e, value);
    }
    if required {
        return Err(missing(e, id, name)?);
    }
    Ok(-1)
}

#[cfg(test)]
mod tests;
