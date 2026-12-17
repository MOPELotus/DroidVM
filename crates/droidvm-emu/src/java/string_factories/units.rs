//! Android 16 `StringFactory` conversions for already validated array slices.
//! The guest uses little-endian byte order. These paths preserve UTF-16 units.
use crate::{strings::MAX_UNITS, Error};

fn limit() -> Error {
    Error::InvalidJavaString("StringFactory result exceeds VM resource limit".into())
}

fn buffer(length: usize) -> Result<Vec<u16>, Error> {
    if length > MAX_UNITS {
        return Err(limit());
    }
    let mut units = Vec::new();
    units
        .try_reserve_exact(length)
        .map_err(|_| Error::Allocation("StringFactory UTF-16 buffer".into()))?;
    Ok(units)
}

pub(in crate::java) fn coded(bytes: &[u8], coder: i8) -> Result<Vec<u16>, Error> {
    // StringFactory.java selects Latin-1 only for CODER_LATIN1. The other
    // branch passes data.length >>> 1 to newStringFromUtf16Bytes.
    if coder == 0 {
        return high_bytes(bytes, 0);
    }
    let pairs = bytes.chunks_exact(2);
    let mut units = buffer(pairs.len())?;
    units.extend(pairs.map(|pair| u16::from_le_bytes([pair[0], pair[1]])));
    Ok(units)
}

pub(in crate::java) fn high_bytes(bytes: &[u8], high: i32) -> Result<Vec<u16>, Error> {
    let mut units = buffer(bytes.len())?;
    let upper = u16::from(high as u8) << 8;
    units.extend(bytes.iter().map(|&byte| upper | u16::from(byte)));
    Ok(units)
}

pub(in crate::java) fn code_points(bytes: &[u8]) -> Result<Vec<u16>, Error> {
    decode_points(bytes, MAX_UNITS)
}

fn decode_points(bytes: &[u8], max_units: usize) -> Result<Vec<u16>, Error> {
    let words = bytes.chunks_exact(4);
    if !words.remainder().is_empty() {
        return Err(Error::InvalidJavaString(
            "truncated StringFactory int[] element".into(),
        ));
    }
    if words.len() > max_units {
        return Err(limit());
    }
    // Character.toChars accepts the entire BMP, including surrogate values.
    // Count the exact output before allocation, keeping pairs indivisible.
    let points = words.map(|word| u32::from_le_bytes(word.try_into().unwrap()));
    let mut length = points.len();
    for point in points.clone() {
        if point > 0x10_ffff {
            // Negative Java ints also fall above this bound as unsigned bits.
            return Err(Error::JavaLinkingUnavailable(
                "Character.toChars needs a VM IllegalArgumentException for an invalid code point"
                    .into(),
            ));
        }
        if point >= 0x1_0000 {
            length += 1;
            if length > max_units {
                return Err(limit());
            }
        }
    }
    let mut units = buffer(length)?;
    for point in points {
        if point < 0x1_0000 {
            units.push(point as u16);
        } else {
            let pair = point - 0x1_0000;
            units.push(0xd800 | (pair >> 10) as u16);
            units.push(0xdc00 | (pair & 0x3ff) as u16);
        }
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(input: &[i32]) -> Vec<u8> {
        input.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    #[test]
    fn latin1_and_legacy_constructors_keep_both_bytes_unsigned() {
        let bytes = [0x00, 0x41, 0x80, 0xff];
        assert_eq!(coded(&bytes, 0).unwrap(), [0, 0x41, 0x80, 0xff]);
        assert_eq!(high_bytes(&bytes[1..3], 0x1234).unwrap(), [0x3441, 0x3480]);
        assert_eq!(
            high_bytes(&bytes, -1).unwrap(),
            [0xff00, 0xff41, 0xff80, 0xffff]
        );
        assert_eq!(
            high_bytes(&bytes, i32::MIN).unwrap(),
            coded(&bytes, 0).unwrap()
        );
        assert_eq!(high_bytes(&[0x00], 0xd8).unwrap(), [0xd800]);
        assert_eq!(high_bytes(&[], -1).unwrap(), Vec::<u16>::new());
    }

    #[test]
    fn nonzero_coder_preserves_bom_and_unpaired_units_ignoring_the_final_odd_byte() {
        let bytes = [0xff, 0xfe, 0x00, 0xd8, 0x34, 0x12, 0xff, 0xdf, 0x80];
        for coder in [1, 2, -1, i8::MIN] {
            assert_eq!(
                coded(&bytes, coder).unwrap(),
                [0xfeff, 0xd800, 0x1234, 0xdfff]
            );
            assert_eq!(coded(&[0x80], coder).unwrap(), Vec::<u16>::new());
        }
        assert_eq!(coded(&[], 0).unwrap(), Vec::<u16>::new());
    }

    #[test]
    fn bmp_surrogates_and_supplementary_boundaries_follow_character_to_chars() {
        let points = ints(&[
            0, 0xd7ff, 0xd800, 0x41, 0xdfff, 0xe000, 0xffff, 0x1_0000, 0x1_f600, 0x10_ffff,
        ]);
        assert_eq!(
            code_points(&points).unwrap(),
            [
                0, 0xd7ff, 0xd800, 0x41, 0xdfff, 0xe000, 0xffff, 0xd800, 0xdc00, 0xd83d, 0xde00,
                0xdbff, 0xdfff,
            ]
        );
        assert_eq!(code_points(&points[12..16]).unwrap(), [0x41]);
        assert_eq!(code_points(&[]).unwrap(), Vec::<u16>::new());
    }

    #[test]
    fn invalid_points_and_incomplete_words_fail_without_replacement() {
        for point in [-1, i32::MIN, 0x11_0000, i32::MAX] {
            assert!(matches!(code_points(&ints(&[0x41, point, 0x42])),
                Err(Error::JavaLinkingUnavailable(message)) if message.contains("IllegalArgumentException")));
        }
        for extra in 1..=3 {
            assert!(matches!(
                code_points(&[0; 7][..4 + extra]),
                Err(Error::InvalidJavaString(_))
            ));
        }
    }

    #[test]
    fn limits_count_utf16_units_after_supplementary_expansion() {
        let points = ints(&[0x41, 0x1_0000]);
        assert_eq!(decode_points(&points, 3).unwrap(), [0x41, 0xd800, 0xdc00]);
        assert!(decode_points(&points, 2).is_err());
        assert!(decode_points(&points, 1).is_err());
        assert_eq!(decode_points(&[], 0).unwrap(), Vec::<u16>::new());
        assert!(matches!(
            buffer(MAX_UNITS + 1),
            Err(Error::InvalidJavaString(_))
        ));
    }
}
