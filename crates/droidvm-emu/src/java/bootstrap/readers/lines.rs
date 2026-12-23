//! Android 16 StreamDecoder.java:273–306,310–394 and BufferedReader.java:170–177,325–403.
use super::{invalid, reference, require, BUFFERED, CAPACITY, INPUT, READER};
use crate::java::{
    arrays,
    bootstrap::streams::input,
    constructors::{assign, throwable},
    monitor,
    values::Value,
};
use crate::{strings, Engine, Error};

fn io(e: &mut Engine, reason: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: throwable::construct_native(
            e,
            "java/io/IOException",
            throwable::Message::Text(reason),
        )?,
    })
}

fn lock(e: &Engine, id: u64) -> Result<u64, Error> {
    reference(e, id, READER, "lock", "Ljava/lang/Object;")
}

// StreamDecoder uses CodingErrorAction.REPLACE (lines 232–237). Only a
// well-formed *incomplete* prefix can be carried into the next read. At EOF
// let the ordinary UTF-8 decoder emit the final replacement character.
fn boundary(bytes: &[u8], eof: bool) -> usize {
    if !eof {
        for n in 1..=bytes.len().min(3) {
            let start = bytes.len() - n;
            if std::str::from_utf8(&bytes[start..]).is_err_and(|err| err.error_len().is_none()) {
                return start;
            }
        }
    }
    bytes.len()
}

pub(super) fn read(e: &mut Engine, reader: u64, buffer: u64) -> Result<i32, Error> {
    if buffer == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    if arrays::descriptor(e, buffer) != Some("[C") {
        return Err(invalid("expected char array"));
    }
    let n = fill(e, reader, buffer)?;
    Ok(if n == 0 && arrays::length(e, buffer)? != 0 {
        -1
    } else {
        n
    })
}

fn fill(e: &mut Engine, reader: u64, buffer: u64) -> Result<i32, Error> {
    require(e, reader, INPUT)?;
    monitor::check_synchronized(e, reader)?;
    let capacity = arrays::length(e, buffer)?;
    let decoder = e
        .java_methods
        .decoders
        .get(&reader)
        .ok_or_else(|| invalid("missing reader decoder"))?;
    if decoder.closed {
        return Err(io(e, "Stream closed")?);
    }
    if capacity == 0 {
        return Ok(0);
    }
    if decoder.pending.is_empty() {
        decode(e, reader)?;
    }
    // A one-unit destination may split a supplementary scalar. Preserve the
    // low surrogate and all other decoded units for the next read.
    let decoder = e.java_methods.decoders.get_mut(&reader).unwrap();
    let mut units = std::mem::take(&mut decoder.pending);
    let n = capacity.min(units.len());
    for (i, &ch) in units.iter().take(n).enumerate() {
        arrays::set_char(e, buffer, i as i32, ch)?;
    }
    if n < units.len() {
        units.drain(..n);
        e.java_methods.decoders.get_mut(&reader).unwrap().pending = units;
    }
    Ok(n as i32)
}

fn decode(e: &mut Engine, reader: u64) -> Result<(), Error> {
    loop {
        let decoder = &e.java_methods.decoders[&reader];
        let bytes = decoder.bytes;
        let head = decoder.carried;
        let n = input::read(
            e,
            decoder.stream,
            bytes,
            head as i32,
            CAPACITY - head as i32,
        )?;
        if n == 0 {
            return Err(io(e, "Underlying input stream returned zero bytes")?);
        }
        if n < -1 || n > CAPACITY - head as i32 {
            return Err(invalid("invalid input stream byte count"));
        }
        let len = head + n.max(0) as usize;
        if len == 0 {
            return Ok(());
        }
        let raw = &mut arrays::byte_slice_mut(e, bytes)?[..len];
        let split = boundary(raw, n < 0);
        // Android's default ICU UTF-8 decoder uses maximal subparts,
        // retaining NUL and BOM. Convert valid supplementary scalars as pairs.
        let text = String::from_utf8_lossy(&raw[..split]);
        let chars = text
            .encode_utf16()
            .collect::<std::collections::VecDeque<_>>();
        raw.copy_within(split.., 0);
        let decoder = e.java_methods.decoders.get_mut(&reader).unwrap();
        decoder.carried = len - split;
        if !chars.is_empty() {
            decoder.pending = chars;
            return Ok(());
        }
    }
}

fn field<'a>(e: &'a Engine, id: u64, name: &str, ty: &str) -> Result<&'a Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|v| v.fields.get(&(BUFFERED.into(), name.into(), ty.into())))
        .ok_or_else(|| Error::InvalidJavaField(format!("BufferedReader.{name}")))
}

pub(super) fn read_line(e: &mut Engine, id: u64) -> Result<u64, Error> {
    monitor::check_synchronized(e, lock(e, id)?)?;
    let reader = reference(e, id, BUFFERED, "in", "Ljava/io/Reader;")?;
    if reader == 0 {
        return Err(io(e, "Stream closed")?);
    }
    let cb = reference(e, id, BUFFERED, "cb", "[C")?;
    let (&Value::Int(mut next), &Value::Int(mut end), &Value::Boolean(mut skip)) = (
        field(e, id, "nextChar", "I")?,
        field(e, id, "nChars", "I")?,
        field(e, id, "skipLF", "Z")?,
    ) else {
        return Err(invalid("invalid reader cursor"));
    };
    if next < 0
        || next > end
        || end > CAPACITY
        || arrays::descriptor(e, cb) != Some("[C")
        || arrays::length(e, cb)? != CAPACITY as usize
    {
        return Err(invalid("invalid reader buffer"));
    }
    let mut line = Vec::new();
    loop {
        if next == end {
            end = fill(e, reader, cb)?;
            if end == 0 {
                return if line.is_empty() {
                    Ok(0)
                } else {
                    strings::create(e, &line)
                };
            }
            next = 0;
            assign(e, id, BUFFERED, "nChars", "I", Value::Int(end))?;
            assign(e, id, BUFFERED, "nextChar", "I", Value::Int(0))?;
        }
        if skip {
            if arrays::get_char(e, cb, next)? == 10 {
                next += 1;
            }
            skip = false;
            assign(e, id, BUFFERED, "skipLF", "Z", Value::Boolean(false))?;
        }
        let mut eol = None;
        while next < end {
            let c = arrays::get_char(e, cb, next)?;
            next += 1;
            if matches!(c, 10 | 13) {
                eol = Some(c);
                break;
            }
            if line.len() == strings::MAX_UNITS {
                return Err(Error::InvalidJavaString(
                    "reader line exceeds VM string limit".into(),
                ));
            }
            line.push(c);
        }
        assign(e, id, BUFFERED, "nextChar", "I", Value::Int(next))?;
        if let Some(c) = eol {
            assign(e, id, BUFFERED, "skipLF", "Z", Value::Boolean(c == 13))?;
            return strings::create(e, &line);
        }
    }
}

// StreamDecoder.java:192–200; BufferedReader.java:534–545. Only the outer
// buffer clears its fields in a finally block when closing the source fails.
pub(super) fn close(e: &mut Engine, id: u64, class: &str) -> Result<(), Error> {
    if class == INPUT {
        monitor::check_synchronized(e, id)?;
        let decoder = e
            .java_methods
            .decoders
            .get(&id)
            .ok_or_else(|| invalid("missing reader decoder"))?;
        if !decoder.closed {
            input::close(e, decoder.stream)?;
            let decoder = e.java_methods.decoders.get_mut(&id).unwrap();
            decoder.closed = true;
            decoder.pending = std::collections::VecDeque::new();
        }
        return Ok(());
    }
    monitor::check_synchronized(e, lock(e, id)?)?;
    let reader = reference(e, id, BUFFERED, "in", "Ljava/io/Reader;")?;
    if reader == 0 {
        return Ok(());
    }
    require(e, reader, INPUT)?;
    let result = close(e, reader, INPUT);
    assign(
        e,
        id,
        BUFFERED,
        "in",
        "Ljava/io/Reader;",
        Value::Reference(0),
    )?;
    assign(e, id, BUFFERED, "cb", "[C", Value::Reference(0))?;
    result
}
