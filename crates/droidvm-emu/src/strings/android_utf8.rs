//! Android 16 production JNI UTF codec, separate from strict DEX modified UTF-8.
//! Matches `jni_internal.cc`'s unchecked visitor and four-byte output policy.
use crate::Error;

pub(super) fn decode(bytes: &[u8], limit: usize) -> Result<Vec<u16>, Error> {
    let mut units = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let first = bytes[cursor];
        let width = if first & 0x80 == 0 {
            1
        } else if first & 0x20 == 0 {
            2
        } else if first & 0x10 == 0 {
            3
        } else {
            4
        };
        let count = if width == 4 { 2 } else { 1 };
        let available = bytes.len() - cursor;
        let count = if available < width { 1 } else { count };
        if units
            .len()
            .checked_add(count)
            .is_none_or(|size| size > limit)
        {
            return Err(Error::InvalidJavaString(
                "Android UTF-8 exceeds resource limit".into(),
            ));
        }
        if available < width {
            // The production visitor substitutes one '?' for the entire truncated tail.
            units.push(u16::from(b'?'));
            break;
        }
        let part = &bytes[cursor..cursor + width];
        match width {
            1 => units.push(u16::from(first)),
            2 => units.push((u16::from(first & 31) << 6) | u16::from(part[1] & 63)),
            3 => units.push(
                (u16::from(first & 15) << 12)
                    | (u16::from(part[1] & 63) << 6)
                    | u16::from(part[2] & 63),
            ),
            _ => {
                let scalar = (u32::from(first & 15) << 18)
                    | (u32::from(part[1] & 63) << 12)
                    | (u32::from(part[2] & 63) << 6)
                    | u32::from(part[3] & 63);
                let payload = scalar.wrapping_sub(0x1_0000);
                units.push(0xd800 | ((payload >> 10) & 1023) as u16);
                units.push(0xdc00 | (payload & 1023) as u16);
            }
        }
        cursor += width;
    }
    Ok(units)
}

pub(super) fn encode(units: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut cursor = 0;
    while cursor < units.len() {
        let unit = units[cursor];
        if (0xd800..=0xdbff).contains(&unit)
            && units
                .get(cursor + 1)
                .is_some_and(|low| (0xdc00..=0xdfff).contains(low))
        {
            let scalar =
                0x1_0000 + (u32::from(unit - 0xd800) << 10) + u32::from(units[cursor + 1] - 0xdc00);
            bytes.extend_from_slice(&[
                0xf0 | (scalar >> 18) as u8,
                0x80 | ((scalar >> 12) & 63) as u8,
                0x80 | ((scalar >> 6) & 63) as u8,
                0x80 | (scalar & 63) as u8,
            ]);
            cursor += 2;
            continue;
        }
        match unit {
            1..=127 => bytes.push(unit as u8),
            0..=0x7ff => {
                bytes.extend_from_slice(&[0xc0 | (unit >> 6) as u8, 0x80 | (unit & 63) as u8]);
            }
            _ => bytes.extend_from_slice(&[
                0xe0 | (unit >> 12) as u8,
                0x80 | ((unit >> 6) & 63) as u8,
                0x80 | (unit & 63) as u8,
            ]),
        }
        cursor += 1;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_output_combines_pairs_but_retains_modified_zero_and_unpaired_units() {
        let units = [65, 0, 0xd83d, 0xde00, 0xd800, 66, 0xdc00];
        let bytes = encode(&units);
        assert_eq!(
            bytes,
            [65, 0xc0, 0x80, 0xf0, 0x9f, 0x98, 0x80, 0xed, 0xa0, 0x80, 66, 0xed, 0xb0, 0x80]
        );
        assert_eq!(decode(&bytes, units.len()).unwrap(), units);
        assert!(droidvm_apk::mutf8::decode(&bytes).is_err());
        assert_eq!(
            decode(&droidvm_apk::mutf8::encode(&units), units.len()).unwrap(),
            units
        );
        for scalar in [0x1_0000_u32, 0x1_f600, 0x10_ffff] {
            let text = char::from_u32(scalar).unwrap().to_string();
            let units: Vec<_> = text.encode_utf16().collect();
            assert_eq!(encode(&units), text.as_bytes());
            assert_eq!(decode(text.as_bytes(), 2).unwrap(), units);
        }
    }
    #[test]
    fn every_supplementary_scalar_matches_standard_four_byte_output() {
        for scalar in 0x1_0000..=0x10_ffff {
            let character = char::from_u32(scalar).unwrap();
            let mut utf16 = [0; 2];
            let units = character.encode_utf16(&mut utf16);
            let mut utf8 = [0; 4];
            let expected = character.encode_utf8(&mut utf8).as_bytes();
            assert_eq!(encode(units), expected);
            assert_eq!(decode(expected, 2).unwrap(), units);
        }
        let units: Vec<u16> = (0..=u16::MAX).collect();
        assert_eq!(decode(&encode(&units), units.len()).unwrap(), units);
    }
    #[test]
    fn production_input_uses_bit_mask_decoding_and_one_replacement_for_truncated_tail() {
        for bytes in [vec![0xc2], vec![0xe1, 0x80], vec![0xf0, 0x9f, 0x98]] {
            assert_eq!(decode(&bytes, 1).unwrap(), [63]);
        }
        assert_eq!(decode(&[65, 0xe1, 0x80], 2).unwrap(), [65, 63]);
        assert_eq!(decode(&[0xc1, 0x81], 1).unwrap(), [65]);
        assert_eq!(decode(&[0x80, b'A'], 1).unwrap(), [1]);
        assert_eq!(
            decode(&[0xf0, 0x80, 0x80, 0x80], 2).unwrap(),
            [0xdbc0, 0xdc00]
        );
        assert!(decode(&[0xf0, 0x90, 0x80, 0x80], 1).is_err());
        assert_eq!(decode(&[], 0).unwrap(), Vec::<u16>::new());
    }
}
