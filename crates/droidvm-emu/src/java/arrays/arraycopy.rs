//! Android 16 ART `runtime/native/java_lang_System.cc`, `System_arraycopy`.
use super::{descriptor, exception, get_reference, length, try_put_reference, Contents};
use crate::java::{assignability::reference_descriptor, types::pretty_reference};
use crate::{Engine, Error};

const STORE: &str = "java/lang/ArrayStoreException";

fn array_type(e: &mut Engine, id: u64, role: &str) -> Result<String, Error> {
    if let Some(ty) = descriptor(e, id) {
        return Ok(ty.into());
    }
    let ty = pretty_reference(&reference_descriptor(e, id)?)?;
    Err(exception(
        e,
        STORE,
        &format!("{role} of type {ty} is not an array"),
    )?)
}

pub(in crate::java) fn copy(
    e: &mut Engine,
    src: u64,
    from: i32,
    dst: u64,
    to: i32,
    count: i32,
) -> Result<(), Error> {
    if src == 0 || dst == 0 {
        let message = if src == 0 {
            "src == null"
        } else {
            "dst == null"
        };
        return Err(exception(e, "java/lang/NullPointerException", message)?);
    }
    let source = array_type(e, src, "source")?;
    let target = array_type(e, dst, "destination")?;
    // VM array lengths are nonnegative Java ints. Subtract only after
    // rejecting negative counts so even Integer.MAX_VALUE cannot wrap.
    let n = length(e, src)? as i32;
    let m = length(e, dst)? as i32;
    if from < 0 || to < 0 || count < 0 || from > n - count || to > m - count {
        return Err(exception(
            e,
            "java/lang/ArrayIndexOutOfBoundsException",
            &format!("src.length={n} srcPos={from} dst.length={m} dstPos={to} length={count}"),
        )?);
    }

    if src == dst {
        let array = e.java_arrays.values.get_mut(&src).unwrap();
        let (start, end, offset) = (from as usize, (from + count) as usize, to as usize);
        match &mut array.contents {
            Contents::References(v) => v.copy_within(start..end, offset),
            Contents::Primitive { width, bytes } => {
                bytes.copy_within(start * *width..end * *width, offset * *width);
            }
        }
        return Ok(());
    }

    // A one-dimensional primitive array has a two-byte descriptor.
    // Treat nested arrays (including int[][]) as arrays of references.
    if source.len() == 2 || target.len() == 2 {
        if source != target {
            let message = format!(
                "Incompatible types: src={}, dst={}",
                pretty_reference(&source)?,
                pretty_reference(&target)?
            );
            return Err(exception(e, STORE, &message)?);
        }
        copy_primitive(e, src, from as usize, dst, to as usize, count as usize);
        return Ok(());
    }
    // A narrowing copy commits each successful store before throwing.
    for i in 0..count {
        let value = get_reference(e, src, from + i)?;
        if !try_put_reference(e, dst, to + i, value)? {
            let ty = pretty_reference(&reference_descriptor(e, value)?)?;
            let array = pretty_reference(&target)?;
            return Err(exception(
                e,
                STORE,
                &format!(
                    "source[{}] of type {ty} cannot be stored in destination array of type {array}",
                    from + i
                ),
            )?);
        }
    }
    Ok(())
}

// Distinct arrays share one map. Bound temporary storage independently of
// the guest length, and preserve raw floating point and integer bit patterns.
fn copy_primitive(e: &mut Engine, src: u64, from: usize, dst: u64, to: usize, count: usize) {
    const CHUNK: usize = 4096;
    let values = &mut e.java_arrays.values;
    let Contents::Primitive { width, .. } = values[&src].contents else {
        unreachable!()
    };
    let mut buf = [0u8; CHUNK];
    let size = count * width;
    for offset in (0..size).step_by(buf.len()) {
        let chunk = &mut buf[..(size - offset).min(CHUNK)];
        let Contents::Primitive { bytes, .. } = &values[&src].contents else {
            unreachable!()
        };
        let start = from * width + offset;
        chunk.copy_from_slice(&bytes[start..start + chunk.len()]);
        let Contents::Primitive { bytes, .. } = &mut values.get_mut(&dst).unwrap().contents else {
            unreachable!()
        };
        let start = to * width + offset;
        bytes[start..start + chunk.len()].copy_from_slice(chunk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::arrays::{allocate, primitive_bytes, put_element};

    #[test]
    fn distinct_primitive_arrays_preserve_bits_offsets_and_chunk_boundaries() {
        let mut e = Engine::new().unwrap();
        for ty in ["[Z", "[B", "[C", "[S", "[I", "[F", "[J", "[D"] {
            let src = allocate(&mut e, "", ty, 4101).unwrap();
            let dst = allocate(&mut e, "", ty, 4102).unwrap();
            let width = primitive_bytes(&e, src).unwrap().len() / 4101;
            for i in [1, 4095, 4098] {
                let bits = if ty == "[Z" {
                    1u64
                } else {
                    u64::MAX - i as u64
                };
                put_element(&mut e, src, i, ty, &bits.to_le_bytes()[..width]).unwrap();
            }
            copy(&mut e, src, 1, dst, 2, 4098).unwrap();
            let out = primitive_bytes(&e, dst).unwrap();
            assert_eq!(
                &out[2 * width..4100 * width],
                &primitive_bytes(&e, src).unwrap()[width..4099 * width]
            );
            assert!(out[..2 * width]
                .iter()
                .chain(&out[4100 * width..])
                .all(|&v| v == 0));
        }
    }

    #[test]
    fn invalid_ranges_and_incompatible_arrays_leave_destination_unchanged() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let src = e.new_byte_array(&[1, 2]).unwrap();
        let dst = e.new_byte_array(&[3, 4]).unwrap();
        let text = e.new_string("text").unwrap();
        let objects = allocate(&mut e, "", "[Ljava/lang/Object;", 1).unwrap();
        let bounds = "java/lang/ArrayIndexOutOfBoundsException";
        let null = "java/lang/NullPointerException";
        for (a, i, b, j, n, expected) in [
            (src, 2, dst, 2, 1, bounds),
            (src, 0, dst, 1, 2, bounds),
            (src, -1, dst, 0, 0, bounds),
            (src, 0, dst, -1, 0, bounds),
            (src, 0, dst, 0, i32::MIN, bounds),
            (src, i32::MAX, dst, 0, 1, bounds),
            (text, 0, 0, 0, 0, null),
            (0, 0, dst, 0, 0, null),
            (src, 0, text, 0, 0, STORE),
            (text, 0, dst, 0, 0, STORE),
            (objects, 0, dst, 0, 1, STORE),
            (src, 0, objects, 0, 0, STORE),
            (objects, 0, dst, 0, 2, bounds),
        ] {
            let error = copy(&mut e, a, i, b, j, n).unwrap_err();
            let Error::UncaughtJavaException { object } = error else {
                panic!("{error:?}")
            };
            assert_eq!(e.java_instances.values[&object].class, expected);
        }
        copy(&mut e, src, 2, dst, 2, 0).unwrap();
        assert_eq!(primitive_bytes(&e, dst).unwrap(), [3, 4]);
    }
}
