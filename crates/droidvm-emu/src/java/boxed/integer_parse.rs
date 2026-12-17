//! Android 16 libcore Integer.java:732–794, 896–898. Integer parsing uses
//! individual UTF-16 code units, including when a pair encodes a decimal digit.

// Android 16 android-16.0.0_r1 external/icu, icu4c/source/common/uchar.cpp
// u_digit and u_charDigitValue. Each BMP block with field 6 in
// icu4c/source/data/unidata/UnicodeData.txt contains ten consecutive digits.
// SHA-256 ff58e5823bd095166564a006e47d111130813dcf8bf234ef79fa51a870edb48f
const ZEROS: [u16; 37] = [
    0x0030, 0x0660, 0x06f0, 0x07c0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6,
    0x0d66, 0x0de6, 0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80,
    0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
    0xff10,
];

fn digit(unit: u16) -> Option<i32> {
    let value = match unit {
        0x41..=0x5a => unit - 0x41 + 10,
        0x61..=0x7a => unit - 0x61 + 10,
        0xff21..=0xff3a => unit - 0xff21 + 10,
        0xff41..=0xff5a => unit - 0xff41 + 10,
        _ => {
            let index = ZEROS.partition_point(|&zero| zero <= unit).checked_sub(1)?;
            let n = unit - ZEROS[index];
            if n > 9 {
                return None;
            }
            n
        }
    };
    Some(i32::from(value))
}

pub(in crate::java) fn parse(units: &[u16], radix: i32) -> Option<i32> {
    i32::try_from(parse_long(units, radix)?).ok()
}

// Long.java:699–752,862–864. Integer and Long use the same UTF-16
// digit conversion. Narrow only after checking the requested signed range.
pub(in crate::java) fn parse_long(units: &[u16], radix: i32) -> Option<i64> {
    let (negative, digits) = match units {
        [0x2d, rest @ ..] => (true, rest),
        [0x2b, rest @ ..] => (false, rest),
        _ => (false, units),
    };
    if digits.is_empty() || !(2..=36).contains(&radix) {
        return None;
    }
    // Accumulate negatively so that the minimum signed value remains representable.
    let mut result = 0i64;
    for &unit in digits {
        let value = digit(unit).filter(|&n| n < radix)?;
        result = result
            .checked_mul(i64::from(radix))?
            .checked_sub(i64::from(value))?;
    }
    if negative {
        Some(result)
    } else {
        result.checked_neg()
    }
}
