//! Ordinary String.getBytes(Charset) encoding, distinct from JNI modified UTF-8.
use crate::{Engine, Error};

fn unavailable() -> Error {
    Error::JavaLinkingUnavailable("unsupported String charset for getBytes".into())
}

pub(in crate::java) fn encode(e: &mut Engine, charset: u64, units: &[u16]) -> Result<u64, Error> {
    if charset == 0 {
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::throw_null(e)?,
        });
    }
    let bytes = encoded(e, charset, units)?;
    let length =
        i32::try_from(bytes.len()).map_err(|_| Error::Allocation("getBytes result".into()))?;
    let array = crate::java::arrays::allocate(e, "java/lang/String", "[B", length)?;
    crate::java::arrays::byte_slice_mut(e, array)?.copy_from_slice(&bytes);
    Ok(array)
}

fn encoded(e: &Engine, charset: u64, units: &[u16]) -> Result<Vec<u8>, Error> {
    let name = match e
        .java_instances
        .values
        .get(&charset)
        .filter(|obj| {
            obj.class == "com/android/icu/charset/CharsetICU"
                && obj.construction == crate::java::instances::Construction::Complete
        })
        .and_then(|object| {
            object.fields.get(&(
                "java/nio/charset/Charset".into(),
                "name".into(),
                "Ljava/lang/String;".into(),
            ))
        }) {
        Some(super::super::values::Value::Reference(name)) => *name,
        _ => {
            return Err(Error::InvalidJavaObject(
                "invalid Charset for getBytes".into(),
            ))
        }
    };
    let name = crate::strings::encode_art_utf8(&crate::strings::contents(e, name)?);
    let mut output = Vec::new();
    match name.as_slice() {
        b"UTF-8" => {
            for ch in char::decode_utf16(units.iter().copied()) {
                output.extend_from_slice(ch.unwrap_or('?').encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
        b"US-ASCII" | b"ISO-8859-1" => {
            let max = if name == b"US-ASCII" { 127 } else { 255 };
            output.extend(
                units
                    .iter()
                    .map(|&ch| if ch <= max { ch as u8 } else { b'?' }),
            );
        }
        b"UTF-16BE" => output.extend(units.iter().flat_map(|u| u.to_be_bytes())),
        b"UTF-16LE" | b"UTF-16" => {
            let little = name == b"UTF-16LE";
            if !little && !units.is_empty() {
                output.extend_from_slice(&[0xfe, 0xff]);
            }
            for ch in char::decode_utf16(units.iter().copied()) {
                for &u in ch
                    .unwrap_or(char::REPLACEMENT_CHARACTER)
                    .encode_utf16(&mut [0; 2])
                    .iter()
                {
                    output.extend(if little {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    });
                }
            }
        }
        _ => return Err(unavailable()),
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};

    fn standard_charset(e: &Engine, field: &str) -> u64 {
        let value = &e.java_methods.classes["java/nio/charset/StandardCharsets"].fields
            [&(field.into(), "Ljava/nio/charset/Charset;".into())];
        match value {
            Value::Reference(id) => *id,
            other => panic!("missing charset {field}: {other:?}"),
        }
    }

    #[test]
    fn utf8_encodes_bmp_and_surrogate_pairs() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, "java/nio/charset/StandardCharsets", 1).unwrap();
        let charset = standard_charset(&e, "UTF_8");
        assert_eq!(encoded(&e, charset, &[0x41, 0x42]).unwrap(), b"AB".to_vec());
        assert_eq!(
            encoded(&e, charset, &[0xd83d, 0xde00]).unwrap(),
            "😀".as_bytes().to_vec()
        );
    }

    #[test]
    fn fixed_endian_utf16_does_not_add_a_bom() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, "java/nio/charset/StandardCharsets", 1).unwrap();
        let charset = standard_charset(&e, "UTF_16BE");
        assert_eq!(
            encoded(&e, charset, &[0x0041, 0x4e2d]).unwrap(),
            vec![0, 0x41, 0x4e, 0x2d]
        );
    }

    #[test]
    fn standard_conversions_replace_unmappable_units_and_throw_on_null() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, "java/nio/charset/StandardCharsets", 1).unwrap();
        for (field, expected) in [
            ("US_ASCII", &b"??"[..]),
            ("ISO_8859_1", &[0xe9, 63]),
            ("UTF_8", &[0xc3, 0xa9, 63]),
            ("UTF_16BE", &[0, 0xe9, 0xd8, 0]),
            ("UTF_16LE", &[0xe9, 0, 0xfd, 0xff]),
            ("UTF_16", &[0xfe, 0xff, 0, 0xe9, 0xff, 0xfd]),
        ] {
            let cs = standard_charset(&e, field);
            let id = encode(&mut e, cs, &[0xe9, 0xd800]).unwrap();
            assert_eq!(
                crate::java::arrays::byte_slice_mut(&mut e, id).unwrap(),
                expected
            );
            assert_eq!(encoded(&e, cs, &[]).unwrap(), Vec::<u8>::new());
        }
        assert!(matches!(
            encode(&mut e, 0, &[]),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
