//! CursorWindow.java:431–437,460–468,495–503,569–577.
//! `android_database_CursorWindow.cpp:56–62,190–288,379–408`.
use super::{start_position, throwable, window, with_reference, Column, Engine, Error};

fn failure(e: &mut Engine, leaf: &str, msg: &str) -> Result<Error, Error> {
    let msg = e.new_string(msg)?;
    Ok(Error::UncaughtJavaException {
        object: throwable::from_reference(e, leaf, msg)?,
    })
}

fn read<T>(
    e: &mut Engine,
    id: u64,
    row: i32,
    col: i32,
    convert: impl FnOnce(&mut Engine, Column) -> Result<T, Error>,
) -> Result<T, Error> {
    with_reference(e, id, |e| {
        let index = row.wrapping_sub(start_position(e, id)?);
        let Some(value) = window(e, id)?.read(index, col) else {
            let msg=format!("Couldn't read row {index}, col {col} from CursorWindow.  Make sure the Cursor is initialized correctly before accessing data from it.");
            return Err(failure(e, throwable::ILLEGAL_STATE, &msg)?);
        };
        convert(e, value)
    })
}

pub(in crate::java) fn get_type(e: &mut Engine, id: u64, row: i32, col: i32) -> Result<i32, Error> {
    with_reference(e, id, |e| {
        let index = row.wrapping_sub(start_position(e, id)?);
        Ok(window(e, id)?.kind(index, col))
    })
}

pub(in crate::java) fn get_long(e: &mut Engine, id: u64, row: i32, col: i32) -> Result<i64, Error> {
    read(e, id, row, col, |e, value| match value {
        Column::Null => Ok(0),
        Column::Integer(v) => Ok(v),
        Column::Float(v) => Ok(v as i64),
        Column::Text(bytes) => crate::libc_strtol::signed_column(&bytes),
        Column::Blob(_) => Err(failure(
            e,
            throwable::SQLITE,
            "Unable to convert BLOB to long",
        )?),
    })
}

pub(in crate::java) fn get_string(
    e: &mut Engine,
    id: u64,
    row: i32,
    col: i32,
) -> Result<u64, Error> {
    read(e, id, row, col, |e, value| match value {
        Column::Null => Ok(0),
        Column::Integer(v) => e.new_string(&v.to_string()),
        Column::Float(v) => e.new_string(&crate::stdio::formatted::float(v, b'g')),
        Column::Text(bytes) if bytes.is_empty() => e.intern_utf16_string(&[]),
        Column::Text(bytes) => e.new_utf16_string(&string16(&bytes)),
        Column::Blob(_) => Err(failure(
            e,
            throwable::SQLITE,
            "Unable to convert BLOB to string",
        )?),
    })
}

pub(in crate::java) fn get_blob(e: &mut Engine, id: u64, row: i32, col: i32) -> Result<u64, Error> {
    read(e, id, row, col, |e, value| match value {
        Column::Null => Ok(0),
        Column::Blob(bytes) => e.new_byte_array(&bytes),
        Column::Text(mut bytes) => {
            bytes.push(0);
            e.new_byte_array(&bytes)
        }
        Column::Integer(_) => Err(failure(
            e,
            throwable::SQLITE,
            "INTEGER data in nativeGetBlob ",
        )?),
        Column::Float(_) => Err(failure(
            e,
            throwable::SQLITE,
            "FLOAT data in nativeGetBlob ",
        )?),
    })
}

// String16.cpp:54–75,136 and Unicode.cpp:393–457,467–534. Unlike
// NewStringUTF, the native String16 conversion preserves single continuation
// bytes, masks trailing bytes and drops the whole text on a truncated tail.
fn string16(mut bytes: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(bytes.len());
    while let Some((&lead, rest)) = bytes.split_first() {
        let (extra, mask) = match lead {
            0..=0xbf => (0, 0xff),
            0xc0..=0xdf => (1, 0x1f),
            0xe0..=0xef => (2, 0x0f),
            _ => (3, 0x07),
        };
        let Some((trail, remainder)) = rest.split_at_checked(extra) else {
            return Vec::new();
        };
        let code = trail
            .iter()
            .fold(u32::from(lead & mask), |v, b| (v << 6) | u32::from(b & 63));
        if code < 0x10000 {
            out.push(code as u16);
        } else {
            let pair = code - 0x10000;
            out.push((0xd800 + (pair >> 10)) as u16);
            out.push((0xdc00 + (pair & 1023)) as u16);
        }
        bytes = remainder;
    }
    out
}
