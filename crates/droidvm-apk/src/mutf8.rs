//! Java modified UTF-8 over UTF-16 code units (without a C terminator).
use crate::ApkError;
fn invalid() -> ApkError {
    ApkError::InvalidMeta("invalid or excessive MUTF-8".into())
}

pub fn decode(bytes: &[u8]) -> Result<Vec<u16>, ApkError> {
    decode_with_limit(bytes, bytes.len())
}

pub fn decode_with_limit(bytes: &[u8], limit: usize) -> Result<Vec<u16>, ApkError> {
    let mut cursor = 0;
    let mut units = Vec::new();
    while cursor < bytes.len() {
        let first = bytes[cursor];
        cursor += 1;
        let unit = match first {
            1..=127 => u16::from(first),
            0xc0..=0xdf => {
                let second = *bytes.get(cursor).ok_or_else(invalid)?;
                cursor += 1;
                if second & 0xc0 != 0x80 {
                    return Err(invalid());
                }
                let value = (u16::from(first & 31) << 6) | u16::from(second & 63);
                if value < 128 && !(first == 0xc0 && second == 0x80) {
                    return Err(invalid());
                }
                value
            }
            0xe0..=0xef => {
                let tail = bytes.get(cursor..cursor + 2).ok_or_else(invalid)?;
                cursor += 2;
                if tail.iter().any(|byte| byte & 0xc0 != 0x80) {
                    return Err(invalid());
                }
                let value = (u16::from(first & 15) << 12)
                    | (u16::from(tail[0] & 63) << 6)
                    | u16::from(tail[1] & 63);
                if value < 2048 {
                    return Err(invalid());
                }
                value
            }
            _ => return Err(invalid()),
        };
        if units.len() >= limit {
            return Err(invalid());
        }
        units.push(unit);
    }
    Ok(units)
}

pub fn encode(units: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &unit in units {
        match unit {
            1..=127 => bytes.push(unit as u8),
            0..=0x7ff => {
                bytes.push(0xc0 | (unit >> 6) as u8);
                bytes.push(0x80 | (unit & 63) as u8);
            }
            _ => {
                bytes.push(0xe0 | (unit >> 12) as u8);
                bytes.push(0x80 | ((unit >> 6) & 63) as u8);
                bytes.push(0x80 | (unit & 63) as u8);
            }
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_utf16_units_roundtrip_including_null_and_surrogates() {
        let units: Vec<_> = (0..=u16::MAX).collect();
        let bytes = encode(&units);
        assert!(!bytes.contains(&0));
        assert_eq!(decode(&bytes).unwrap(), units);
        assert_eq!(
            encode(&[0, 0xd83d, 0xde00]),
            [0xc0, 0x80, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]
        );
    }
    #[test]
    fn malformed_utf8_and_limits_fail_explicitly() {
        for bytes in [
            &[0][..],
            &[0xc0, 0x81],
            &[0xe0, 0x80, 0x80],
            &[0xf0, 0x90, 0x80, 0x80],
            &[0xe1, 0x80],
        ] {
            assert!(decode(bytes).is_err());
        }
        assert!(decode_with_limit(b"abc", 2).is_err());
        assert_eq!(decode_with_limit(&[], 0).unwrap(), Vec::<u16>::new());
    }
}
