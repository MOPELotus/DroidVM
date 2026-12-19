//! Android 16 CursorWindow.java:48–68,144–175,204–234,250–344,750–805.
//! Local windows only. Handles identify owned Rust storage in this engine.
mod read;
mod storage;
pub(in crate::java) use super::sqlite_database::acquire_reference;
use super::{
    class_value::store,
    parcelling,
    sqlite_database::{initialize_closable, release_count, track_closure, CLOSABLE},
    sqlite_global::resource,
    streams::close_guard,
    weak_map::get,
};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    values::Value,
};
use crate::{sqlite::Column, strings, Engine, Error};
pub(in crate::java) use read::{get_blob, get_long, get_string, get_type};
use std::collections::HashMap;
use storage::Window;

const OWNER: &str = "android/database/CursorWindow";
const NAME: &str = "Ljava/lang/String;";
const GUARD: &str = "Ldalvik/system/CloseGuard;";
const SIZE: &str = "sCursorWindowSize";

#[derive(Clone, Debug, Default)]
pub(in crate::java) struct Store {
    next: u64,
    values: HashMap<u64, (u64, Window)>,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid CursorWindow".into())
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    store(e, OWNER, SIZE, "I", Operand::Word(u32::MAX))?;
    parcelling::creator(e, OWNER)
}

pub(in crate::java) fn new_default(e: &mut Engine, name: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    let Value::Int(mut size) = e.java_methods.classes[OWNER].fields[&(SIZE.into(), "I".into())]
    else {
        return Err(invalid());
    };
    if size < 0 {
        let table = e.framework_resources(e.active_apk_loader()?)?;
        size = (resource(
            &table.directory,
            0x010e_0048,
            "config_cursorWindowSize",
            "integer",
            0x10,
        )? as i32)
            .wrapping_mul(1024);
        store(e, OWNER, SIZE, "I", Operand::Word(size as u32))?;
    }
    new(e, name, size)
}

pub(in crate::java) fn new(e: &mut Engine, name: u64, size: i32) -> Result<u64, Error> {
    construct(e, &[CLOSABLE, OWNER], |e, id, owner| {
        if owner == CLOSABLE {
            return initialize_closable(e, id);
        }
        if size < 0 {
            let msg = e.new_string("Window size cannot be less than 0")?;
            return Err(Error::UncaughtJavaException {
                object: throwable::from_reference(e, "java/lang/IllegalArgumentException", msg)?,
            });
        }
        set_start_position(e, id, 0)?;
        let name = if name == 0 || strings::contents(e, name)?.is_empty() {
            e.intern_utf16_string(&"<unnamed>".encode_utf16().collect::<Vec<_>>())?
        } else {
            name
        };
        assign(e, id, OWNER, "mName", NAME, Value::Reference(name))?;
        let windows = &mut e.java_methods.windows;
        windows.next += 1;
        if windows.next >= 1 << 48 {
            return Err(invalid());
        }
        let handle = 0x0021_0000_0000_0000 | windows.next;
        windows
            .values
            .insert(handle, (id, Window::new(size as usize)));
        assign(e, id, OWNER, "mWindowPtr", "J", Value::Long(handle as i64))?;
        let guard = close_guard::get(e)?;
        let closer =
            e.intern_utf16_string(&"CursorWindow.close".encode_utf16().collect::<Vec<_>>())?;
        close_guard::open(e, guard, closer)?;
        assign(e, id, OWNER, "mCloseGuard", GUARD, Value::Reference(guard))
    })
}

fn handle(e: &Engine, id: u64) -> Result<u64, Error> {
    match get(e, id, "mWindowPtr", "J")? {
        Value::Long(ptr) => Ok(ptr as u64),
        _ => Err(invalid()),
    }
}

fn window(e: &mut Engine, id: u64) -> Result<&mut Window, Error> {
    let ptr = handle(e, id)?;
    e.java_methods
        .windows
        .values
        .get_mut(&ptr)
        .filter(|(owner, _)| *owner == id)
        .map(|(_, window)| window)
        .ok_or_else(invalid)
}

pub(in crate::java) fn to_string(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let Value::Reference(name) = get(e, id, "mName", NAME)? else {
        return Err(invalid());
    };
    let mut text = strings::contents(e, name)?.to_vec();
    text.extend(format!(" {{{:x}}}", handle(e, id)?).encode_utf16());
    e.new_utf16_string(&text)
}

pub(in crate::java) fn release_reference(e: &mut Engine, id: u64) -> Result<(), Error> {
    if release_count(e, id)? {
        let Value::Reference(guard) = get(e, id, "mCloseGuard", GUARD)? else {
            return Err(invalid());
        };
        if guard != 0 {
            close_guard::close(e, guard)?;
        }
        let ptr = handle(e, id)?;
        if ptr != 0 {
            window(e, id)?;
            e.java_methods.windows.values.remove(&ptr);
            assign(e, id, OWNER, "mWindowPtr", "J", Value::Long(0))?;
        }
    }
    Ok(())
}

pub(in crate::java) fn close(e: &mut Engine, id: u64) -> Result<(), Error> {
    release_reference(e, id)?;
    track_closure(e, id)
}

fn with_reference<T>(
    e: &mut Engine,
    id: u64,
    body: impl FnOnce(&mut Engine) -> Result<T, Error>,
) -> Result<T, Error> {
    acquire_reference(e, id)?;
    let result = body(e);
    if matches!(result, Ok(_) | Err(Error::UncaughtJavaException { .. })) {
        release_reference(e, id)?;
    }
    result
}

pub(in crate::java) fn start_position(e: &Engine, id: u64) -> Result<i32, Error> {
    match get(e, id, "mStartPos", "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(invalid()),
    }
}
pub(in crate::java) fn set_start_position(
    e: &mut Engine,
    id: u64,
    start: i32,
) -> Result<(), Error> {
    assign(e, id, OWNER, "mStartPos", "I", Value::Int(start))
}
pub(in crate::java) fn clear(e: &mut Engine, id: u64) -> Result<(), Error> {
    with_reference(e, id, |e| {
        set_start_position(e, id, 0)?;
        native_clear(e, id)
    })
}
pub(in crate::java) fn num_rows(e: &mut Engine, id: u64) -> Result<i32, Error> {
    with_reference(e, id, |e| Ok(window(e, id)?.rows as i32))
}

// SQLiteConnection.cpp:725–816 writes window-relative rows under a held reference.
pub(in crate::java) fn native_clear(e: &mut Engine, id: u64) -> Result<(), Error> {
    window(e, id)?.clear();
    Ok(())
}
pub(in crate::java) fn set_num_columns(e: &mut Engine, id: u64, count: i32) -> Result<bool, Error> {
    Ok(window(e, id)?.set_columns(count as u32))
}
pub(in crate::java) fn alloc_row(e: &mut Engine, id: u64) -> Result<bool, Error> {
    Ok(window(e, id)?.alloc_row())
}
pub(in crate::java) fn free_last_row(e: &mut Engine, id: u64) -> Result<(), Error> {
    window(e, id)?.free_last_row();
    Ok(())
}
pub(in crate::java) fn put(
    e: &mut Engine,
    id: u64,
    row: i32,
    col: i32,
    value: Column,
) -> Result<bool, Error> {
    Ok(window(e, id)?.write(row, col, value))
}

#[cfg(test)]
mod tests;
