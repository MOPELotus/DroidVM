//! FileInputStream.java:343–355, IoTracker.java:30–46, IoBridge.java:598–615.
use super::super::TRACKER;
use super::{assign, errors, field, invalid, number, reference, Value, FD, FILE};
use crate::java::{arrays, constructors::throwable};
use crate::{Engine, Error};
use droidvm_fs::Target;

fn track(e: &mut Engine, id: u64, count: i32) -> Result<(), Error> {
    let tracker = reference(e, id, "tracker", "Llibcore/io/IoTracker;")?;
    let mut increment = |key: &str, n: i32| -> Result<i32, Error> {
        let Value::Int(value) = field(e, tracker, TRACKER, key, "I")? else {
            return Err(invalid("missing I/O counter"));
        };
        let sum = value.wrapping_add(n);
        assign(e, tracker, TRACKER, key, "I", Value::Int(sum))?;
        Ok(sum)
    };
    let ops = increment("opCount", 1)?;
    let total = increment("totalByteCount", count)?;
    // Default lax BlockGuard policy has no callback effects.
    if ops > 10 && total < 5120 {
        assign(e, tracker, TRACKER, "isOpen", "Z", Value::Boolean(false))?;
    }
    Ok(())
}

fn copy(e: &mut Engine, raw: i32, bytes: u64, offset: usize, count: usize) -> Result<i32, Error> {
    let Some(descriptor) = e.descriptors.get(raw).filter(|d| d.readable()) else {
        return Err(errors::errno(e, None, 9)?);
    };
    let data = match descriptor.target {
        Target::Regular | Target::Snapshot => e
            .descriptors
            .snapshot_remaining(raw)
            .map(|v| v[..v.len().min(count)].to_vec()),
        Target::Writable => e
            .descriptors
            .writable_position(raw)
            .and_then(|pos| e.descriptors.writable_at(raw, pos))
            .map(|mut v| {
                v.truncate(count);
                v
            }),
        Target::Null => return Ok(-1),
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported file input descriptor".into(),
            ))
        }
    }
    .ok_or_else(|| invalid("invalid guest input cursor"))?;
    if data.is_empty() {
        return Ok(-1);
    }
    arrays::byte_slice_mut(e, bytes)?[offset..offset + data.len()].copy_from_slice(&data);
    let advanced = if descriptor.target == Target::Writable {
        e.descriptors.advance_writable(raw, data.len())
    } else {
        e.descriptors.advance_snapshot(raw, data.len())
    };
    if !advanced {
        return Err(invalid("guest file cursor advance failed"));
    }
    Ok(data.len() as i32)
}

pub(in crate::java) fn read(
    e: &mut Engine,
    stream: u64,
    bytes: u64,
    offset: i32,
    count: i32,
) -> Result<i32, Error> {
    if field(e, stream, FILE, "closed", "Z")? == Value::Boolean(true) && count > 0 {
        return Err(errors::exception(
            e,
            "java/io/IOException",
            "Stream Closed",
        )?);
    }
    track(e, stream, count)?;
    if bytes == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let len = arrays::byte_slice_mut(e, bytes)?.len() as i32;
    if offset < 0 || count < 0 || offset > len - count {
        let text = format!("length={len}; regionStart={offset}; regionLength={count}");
        return Err(errors::exception(
            e,
            "java/lang/ArrayIndexOutOfBoundsException",
            &text,
        )?);
    }
    if count == 0 {
        return Ok(0);
    }
    let descriptor = reference(e, stream, "fd", FD)?;
    let raw = number(e, stream, descriptor)?;
    copy(e, raw, bytes, offset as usize, count as usize)
}
