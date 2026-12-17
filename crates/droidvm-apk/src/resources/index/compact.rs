//! Android 16 ResourceTypes.h:1613–1649, compact simple entries.
use super::{invalid, value, word, ApkError, DefaultValue};

pub(super) fn decode(b: &[u8], strings: usize) -> Result<Option<(u32, DefaultValue)>, ApkError> {
    let header = word(b, 0)?;
    let flags = (header >> 16) as u8;
    if flags & 0x08 == 0 {
        return Ok(None);
    }
    // Compact entries may be public or weak, but never complex.
    if flags & !0x0e != 0 {
        return Err(invalid("不支持的紧凑条目标志"));
    }
    let key = header & 0xffff;
    let mut raw = *b
        .first_chunk::<8>()
        .ok_or_else(|| invalid("紧凑条目截断"))?;
    // Restore Res_value.size and res0, preserving the type byte and data.
    raw[..3].copy_from_slice(&[8, 0, 0]);
    Ok(Some((key, value(&raw, strings)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_entries_share_normal_value_validation() {
        let entry = [0x34, 0x12, 0x0e, 3, 1, 0, 0, 0];
        assert_eq!(
            decode(&entry, 2).unwrap(),
            Some((0x1234, DefaultValue::Simple { kind: 3, data: 1 }))
        );
        assert!(decode(&entry, 1).is_err());
        for len in 0..8 {
            assert!(decode(&entry[..len], 2).is_err());
        }
        for (at, bad) in [(2, 9), (2, 0x18), (2, 0x88), (3, 9)] {
            let mut bytes = entry;
            bytes[at] = bad;
            assert!(decode(&bytes, 2).is_err());
        }
        assert_eq!(decode(&[8, 0, 2, 0, 0, 0, 0, 0], 0).unwrap(), None);
    }

    #[test]
    fn compact_integer_uses_all_data_bits_and_only_eight_bytes() {
        let bytes = [255, 255, 8, 0x10, 4, 3, 2, 0x81, 0xff];
        assert_eq!(
            decode(&bytes, 0).unwrap(),
            Some((
                65535,
                DefaultValue::Simple {
                    kind: 0x10,
                    data: 0x8102_0304
                }
            ))
        );
    }
}
