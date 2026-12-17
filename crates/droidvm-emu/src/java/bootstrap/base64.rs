//! Android 16 Base64 public static entry points.
use crate::java::{arrays, bytecode::Register, constructors::throwable};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;
const OWNER: &str = "android/util/Base64";
const METHODS: [(&str, &str); 7] = [
    ("decode", "(Ljava/lang/String;I)[B"),
    ("decode", "([BI)[B"),
    ("decode", "([BIII)[B"),
    ("encode", "([BI)[B"),
    ("encode", "([BIII)[B"),
    ("encodeToString", "([BI)Ljava/lang/String;"),
    ("encodeToString", "([BIII)Ljava/lang/String;"),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 9,
            code: None,
        })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, descriptor)) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && matches!(
                c.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::Base64)
            )
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == descriptor
                    && m.access_flags == 9
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected Base64 declaration".into(),
        ));
    }
    Ok(true)
}
fn exception(e: &mut Engine, class: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: throwable::construct(e, class, throwable::Message::Text(""))?,
    })
}
fn alphabet(flags: i32) -> &'static [u8; 64] {
    if flags & 8 == 0 {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    }
}
fn encode(input: &[u8], flags: i32) -> Vec<u8> {
    let abc = alphabet(flags);
    let mut out = Vec::new();
    for line in input.chunks(57) {
        for chunk in line.chunks(3) {
            let bits = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i < chunk.len() + 1 {
                    out.push(abc[((bits >> (18 - 6 * i)) & 63) as usize]);
                } else if flags & 1 == 0 {
                    out.push(b'=');
                }
            }
        }
        if flags & 2 == 0 {
            if flags & 4 != 0 {
                out.push(b'\r');
            }
            out.push(b'\n');
        }
    }
    out
}
fn decode(input: &[u8], flags: i32) -> Option<Vec<u8>> {
    decode_prefix(input, flags, true)
}
fn decode_prefix(input: &[u8], flags: i32, finish: bool) -> Option<Vec<u8>> {
    let abc = alphabet(flags);
    let mut out = Vec::new();
    let mut state = 0;
    let mut bits = 0u32;
    for &b in input {
        if let Some(v) = abc.iter().position(|&a| a == b) {
            if state >= 4 {
                return None;
            }
            bits = (bits << 6) | v as u32;
            state += 1;
            if state == 4 {
                out.extend_from_slice(&[(bits >> 16) as u8, (bits >> 8) as u8, bits as u8]);
                state = 0;
                bits = 0;
            }
        } else if b == b'=' {
            match state {
                2 => {
                    out.push((bits >> 4) as u8);
                    state = 4;
                }
                3 => {
                    out.extend_from_slice(&[(bits >> 10) as u8, (bits >> 2) as u8]);
                    state = 5;
                }
                4 => state = 5,
                _ => return None,
            }
        }
    }
    if !finish {
        return Some(out);
    }
    match state {
        0 | 5 => {}
        2 => out.push((bits >> 4) as u8),
        3 => out.extend_from_slice(&[(bits >> 10) as u8, (bits >> 2) as u8]),
        _ => return None,
    }
    Some(out)
}
fn string_bytes(e: &Engine, id: u64) -> Result<Vec<u8>, Error> {
    let units = strings::contents(e, id)?;
    let mut bytes = Vec::new();
    for ch in char::decode_utf16(units.iter().copied()) {
        bytes.extend_from_slice(ch.unwrap_or('?').encode_utf8(&mut [0; 4]).as_bytes());
    }
    Ok(bytes)
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    name: &str,
    descriptor: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let invalid = || Error::InvalidJavaMethod("invalid Base64 arguments".into());
    let word = |r: &Register| {
        if let Register::Word(w) = r {
            Ok(*w as i32)
        } else {
            Err(invalid())
        }
    };
    let id = match args.first() {
        Some(Register::Reference(id)) => *id,
        Some(Register::Word(0)) => 0,
        _ => return Err(invalid()),
    };
    let sliced = descriptor.starts_with("([BIII)");
    let (offset, len, flags) = match args {
        [_, f] if !sliced => (0, None, word(f)?),
        [_, o, l, f] if sliced => (word(o)?, Some(word(l)?), word(f)?),
        _ => return Err(invalid()),
    };
    // Whole-array overloads dereference input.length before entering the slice body.
    if id == 0 && !sliced {
        return Err(exception(e, "java/lang/NullPointerException")?);
    }
    let input = if descriptor.starts_with("(Ljava/lang/String;") {
        string_bytes(e, id)?
    } else if id == 0 {
        Vec::new()
    } else {
        if arrays::descriptor(e, id) != Some("[B") {
            return Err(Error::InvalidJavaObject("Base64 requires [B".into()));
        }
        arrays::primitive_bytes(e, id)?.to_vec()
    };
    let len = len.unwrap_or(
        i32::try_from(input.len()).map_err(|_| Error::Allocation("Base64 input length".into()))?,
    );
    // Match Java signed arithmetic for the allocation expression; reject positive overflow explicitly.
    let capacity = if name == "decode" {
        i64::from(len) * 3 / 4
    } else {
        let mut n = i64::from(len / 3) * 4;
        if len % 3 > 0 {
            n += if flags & 1 == 0 {
                4
            } else {
                i64::from(len % 3) + 1
            };
        }
        if flags & 2 == 0 && len > 0 {
            n += i64::from((len - 1) / 57 + 1) * if flags & 4 != 0 { 2 } else { 1 };
        }
        n
    };
    if capacity < 0 {
        return Err(exception(e, "java/lang/NegativeArraySizeException")?);
    }
    if capacity > i64::from(i32::MAX) || (name == "decode" && len.checked_mul(3).is_none()) {
        return Err(Error::Allocation("Base64 output length overflow".into()));
    }
    let end = offset
        .checked_add(len)
        .ok_or_else(|| Error::Allocation("Base64 input range overflow".into()))?;
    // AOSP processes no input when end <= offset. In particular decode(...,-1,...) allocates zero bytes.
    let data = if end <= offset {
        &[][..]
    } else {
        if id == 0 {
            return Err(exception(e, "java/lang/NullPointerException")?);
        }
        if offset < 0 || end as usize > input.len() {
            if name == "decode"
                && offset >= 0
                && (offset as usize) < input.len()
                && decode_prefix(&input[offset as usize..], flags, false).is_none()
            {
                return Err(Error::UncaughtJavaException {
                    object: throwable::argument_with_message(e, "bad base-64")?,
                });
            }
            return Err(exception(e, "java/lang/ArrayIndexOutOfBoundsException")?);
        }
        &input[offset as usize..end as usize]
    };
    let output = if name == "decode" {
        match decode(data, flags) {
            Some(bytes) => bytes,
            None => {
                return Err(Error::UncaughtJavaException {
                    object: throwable::argument_with_message(e, "bad base-64")?,
                })
            }
        }
    } else {
        encode(data, flags)
    };
    if name == "encodeToString" {
        strings::create(e, &output.iter().map(|&b| u16::from(b)).collect::<Vec<_>>())
    } else {
        e.new_byte_array(&output)
    }
}
#[cfg(test)]
mod tests;
