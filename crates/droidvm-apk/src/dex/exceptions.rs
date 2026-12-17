//! DEX `code_item` exception metadata. Instruction boundaries belong to the VM.
//! Android 16 `DexFileVerifier::CheckIntraCodeItem` and `CheckAndGetHandlerOffsets`.
use super::{invalid, Dex};
use crate::ApkError;
use serde::Serialize;
use std::mem::size_of;

// Per code_item host budget. Repeated short type indices can expand to long names.
const TABLE_BUDGET: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExceptionTable {
    pub ranges: Vec<TryRange>,
    pub handlers: Vec<Handler>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TryRange {
    pub start: u32,
    /// Exclusive end in 16-bit code units.
    pub end: u32,
    /// Index in `ExceptionTable.handlers`. Multiple ranges can share a handler.
    pub handler: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Handler {
    /// Class descriptors and handler PCs in declared catch order.
    pub typed: Vec<(String, u32)>,
    pub catch_all: Option<u32>,
}

fn reserve<T>(count: usize, budget: &mut usize) -> Result<Vec<T>, ApkError> {
    let bytes = count.checked_mul(size_of::<T>()).ok_or_else(invalid)?;
    *budget = budget.checked_sub(bytes).ok_or_else(invalid)?;
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(|_| invalid())?;
    Ok(entries)
}

pub(super) fn sleb(dex: &Dex<'_>, cursor: &mut usize) -> Result<i32, ApkError> {
    // Keep all 35 payload bits until sign extension. Conversion then rejects
    // a fifth byte outside 00..07 or 78..7f, without first truncating it.
    let mut value = 0_i64;
    for shift in (0..35).step_by(7) {
        let byte = dex.slice(*cursor, 1)?[0];
        *cursor += 1;
        value |= i64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            if byte & 0x40 != 0 {
                value |= -1_i64 << (shift + 7);
            }
            return i32::try_from(value).map_err(|_| invalid());
        }
    }
    Err(invalid())
}

fn catch_type(dex: &Dex<'_>, index: usize, budget: &mut usize) -> Result<String, ApkError> {
    if index >= usize::from(u16::MAX) {
        return Err(invalid());
    }
    // Bound the existing descriptor decoder's terminator scan and expansion
    // before resolving a type. One UTF-16 unit uses at most three MUTF-8 bytes.
    let string = dex.u32(dex.entry(1, index, 4)?)? as usize;
    let mut cursor = dex.u32(dex.entry(0, string, 4)?)? as usize;
    let length = dex.uleb(&mut cursor)? as usize;
    let max_bytes = length.checked_mul(3).ok_or_else(invalid)?;
    *budget = budget.checked_sub(max_bytes).ok_or_else(invalid)?;
    let remaining = &dex.bytes[cursor..];
    if !remaining[..remaining.len().min(max_bytes + 1)].contains(&0) {
        return Err(invalid());
    }
    let descriptor = dex.type_descriptor(index)?;
    let name = descriptor
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .ok_or_else(invalid)?;
    if name.split('/').any(str::is_empty) || name.contains(['.', ';', '[', '\0']) {
        return Err(invalid());
    }
    Ok(descriptor)
}

fn read_handler(
    dex: &Dex<'_>,
    cursor: &mut usize,
    units: usize,
    budget: &mut usize,
) -> Result<Handler, ApkError> {
    let size = sleb(dex, cursor)?;
    let count = size.unsigned_abs() as usize;
    if count > 65_536 {
        return Err(invalid());
    }
    // At least one byte per type and target, plus the optional catch-all.
    dex.slice(*cursor, count * 2 + usize::from(size <= 0))?;
    let mut typed = reserve(count, budget)?;
    let target = |position: &mut usize| {
        let pc = dex.uleb(position)?;
        if pc as usize >= units {
            return Err(invalid());
        }
        Ok(pc)
    };
    for _ in 0..count {
        let index = dex.uleb(cursor)? as usize;
        typed.push((catch_type(dex, index, budget)?, target(cursor)?));
    }
    let catch_all = (size <= 0).then(|| target(cursor)).transpose()?;
    Ok(Handler { typed, catch_all })
}

pub(super) fn parse(
    dex: &Dex<'_>,
    offset: usize,
    units: usize,
    tries: u16,
) -> Result<Option<ExceptionTable>, ApkError> {
    if offset % 4 != 0 {
        return Err(invalid());
    }
    let size = units
        .checked_mul(2)
        .and_then(|n| n.checked_add(16))
        .ok_or_else(invalid)?;
    dex.slice(offset, size)?;
    if tries == 0 {
        return Ok(None);
    }
    let mut first = offset + size;
    if units % 2 != 0 {
        if dex.u16(first)? != 0 {
            return Err(invalid());
        }
        first += 2;
    }
    let range_bytes = usize::from(tries) * 8;
    dex.slice(first, range_bytes)?;
    // handler_off counts bytes from the start of the list, including its ULEB.
    let base = first + range_bytes;
    let mut cursor = base;
    let count = dex.uleb(&mut cursor)? as usize;
    if !(1..=65_535).contains(&count) {
        return Err(invalid());
    }
    dex.slice(cursor, count * 2)?;
    let mut budget = TABLE_BUDGET;
    let mut starts = reserve(count, &mut budget)?;
    let mut handlers = reserve(count, &mut budget)?;
    for _ in 0..count {
        starts.push(cursor - base);
        handlers.push(read_handler(dex, &mut cursor, units, &mut budget)?);
    }
    let mut ranges = reserve(usize::from(tries), &mut budget)?;
    let mut previous_end = 0;
    for entry in (first..base).step_by(8) {
        let start = dex.u32(entry)?;
        let length = u32::from(dex.u16(entry + 4)?);
        let end = start.checked_add(length).ok_or_else(invalid)?;
        if length == 0 || start < previous_end || end as usize > units {
            return Err(invalid());
        }
        let handler_offset = usize::from(dex.u16(entry + 6)?);
        let handler = starts
            .binary_search(&handler_offset)
            .map_err(|_| invalid())?;
        ranges.push(TryRange {
            start,
            end,
            handler,
        });
        previous_end = end;
    }
    Ok(Some(ExceptionTable { ranges, handlers }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: usize = 64;
    const ONE: [(u32, u16, u16); 1] = [(0, 1, 1)];

    fn dex(bytes: &[u8]) -> Dex<'_> {
        Dex {
            bytes,
            tables: [(4, 0), (4, 16), (0, 0), (0, 0), (0, 0), (0, 0)],
        }
    }

    fn fixture(units: u32, ranges: &[(u32, u16, u16)], encoded: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; CODE + 16 + units as usize * 2];
        for (index, name) in ["LE;", "LF;", "I", "[LE;"].iter().enumerate() {
            let start = 32 + index * 8;
            bytes[index * 4..index * 4 + 4].copy_from_slice(&(start as u32).to_le_bytes());
            bytes[16 + index * 4..20 + index * 4].copy_from_slice(&(index as u32).to_le_bytes());
            bytes[start] = name.len() as u8;
            bytes[start + 1..start + 1 + name.len()].copy_from_slice(name.as_bytes());
        }
        bytes[CODE + 6..CODE + 8].copy_from_slice(&(ranges.len() as u16).to_le_bytes());
        bytes[CODE + 12..CODE + 16].copy_from_slice(&units.to_le_bytes());
        if !ranges.is_empty() && units % 2 != 0 {
            bytes.extend_from_slice(&[0, 0]);
        }
        for &(start, length, handler) in ranges {
            bytes.extend_from_slice(&start.to_le_bytes());
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes.extend_from_slice(&handler.to_le_bytes());
        }
        bytes.extend_from_slice(encoded);
        bytes
    }

    fn table(bytes: &[u8]) -> Result<Option<ExceptionTable>, ApkError> {
        let d = dex(bytes);
        parse(&d, CODE, d.u32(CODE + 12)? as usize, d.u16(CODE + 6)?)
    }

    #[test]
    fn ranges_share_handlers_in_encoded_order_and_keep_the_typed_catch_order() {
        // At byte 1: two typed catches followed by a catch-all. At 7: catch-all only.
        let bytes = fixture(
            6,
            &[(0, 2, 7), (2, 1, 1), (4, 2, 7)],
            &[2, 0x7e, 1, 2, 0, 3, 4, 0, 5],
        );
        let decoded = table(&bytes).unwrap().unwrap();
        assert_eq!(
            decoded.ranges,
            [
                TryRange {
                    start: 0,
                    end: 2,
                    handler: 1
                },
                TryRange {
                    start: 2,
                    end: 3,
                    handler: 0
                },
                TryRange {
                    start: 4,
                    end: 6,
                    handler: 1
                },
            ]
        );
        assert_eq!(
            decoded.handlers,
            [
                Handler {
                    typed: vec![("LF;".into(), 2), ("LE;".into(), 3)],
                    catch_all: Some(4)
                },
                Handler {
                    typed: vec![],
                    catch_all: Some(5)
                },
            ]
        );
        // A positive size ends immediately after its typed targets.
        let bytes = fixture(129, &ONE, &[1, 1, 0, 0x80, 1]);
        let handler = &table(&bytes).unwrap().unwrap().handlers[0];
        assert_eq!(handler.typed, [("LE;".into(), 128)]);
        assert_eq!(handler.catch_all, None);
    }

    #[test]
    fn offsets_include_the_complete_uleb_header_and_must_start_a_handler() {
        let mut encoded = vec![0x80, 1]; // 128 lists, 2 bytes each
        for _ in 0..128 {
            encoded.extend_from_slice(&[0, 1]);
        }
        let decoded = table(&fixture(2, &[(0, 1, 2), (1, 1, 256)], &encoded))
            .unwrap()
            .unwrap();
        assert_eq!(decoded.ranges[0].handler, 0);
        assert_eq!(decoded.ranges[1].handler, 127);
        for bad in [0, 1, 3, 257, 258, u16::MAX] {
            assert!(
                table(&fixture(2, &[(0, 1, bad)], &encoded)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn alignment_padding_bounds_and_truncation_are_checked() {
        let plain = fixture(3, &[], &[]);
        assert_eq!(table(&plain).unwrap(), None);
        let mut bytes = fixture(3, &ONE, &[1, 0x7f, 0, 1, 2]);
        assert!(table(&bytes).unwrap().is_some());
        for len in 0..bytes.len() {
            assert!(table(&bytes[..len]).is_err(), "prefix length {len}");
        }
        bytes[CODE + 16 + 6] = 1;
        assert!(table(&bytes).is_err());
        let d = dex(&bytes);
        assert!(parse(&d, CODE + 2, 1, 0).is_err());
        assert!(parse(&d, usize::MAX - 3, 2, 1).is_err());
        assert!(parse(&d, CODE, usize::MAX, 1).is_err());
    }

    #[test]
    fn protected_ranges_are_nonempty_sorted_disjoint_and_in_bounds() {
        for ranges in [
            vec![(0, 0, 1)],
            vec![(3, 2, 1)],
            vec![(4, 1, 1)],
            vec![(u32::MAX, 1, 1)],
            vec![(0, 3, 1), (2, 1, 1)],
            vec![(2, 1, 1), (0, 1, 1)],
        ] {
            assert!(
                table(&fixture(4, &ranges, &[1, 0, 0])).is_err(),
                "{ranges:?}"
            );
        }
    }

    #[test]
    fn invalid_counts_addresses_and_catch_types_fail_even_in_unused_handlers() {
        let cases: &[&[u8]] = &[
            &[0],
            &[0x80, 0x80, 4],                      // 65536 handlers
            &[0x81, 0x80, 0x80, 0x80, 0x10, 0, 0], // overflow in fifth ULEB byte
            &[1, 0x81, 0x80, 4],                   // 65537 typed catches
            &[1, 0x80, 0x80, 0x80, 0x80, 0x78],    // i32::MIN
            &[1, 0, 2],                            // catch-all past end
            &[1, 1, 0, 2],                         // typed target past end
            &[1, 1, 2, 0],                         // primitive
            &[1, 1, 3, 0],                         // array
            &[1, 1, 4, 0],                         // invalid type index
            &[2, 0, 1, 0, 2],                      // second, unreferenced catch-all
        ];
        for encoded in cases {
            assert!(table(&fixture(2, &ONE, encoded)).is_err(), "{encoded:x?}");
        }
    }

    #[test]
    fn sleb_sign_extension_must_fit_the_full_32_bit_result() {
        for (bytes, expected) in [
            ([0xff, 0xff, 0xff, 0xff, 0x07], i32::MAX),
            ([0x80, 0x80, 0x80, 0x80, 0x78], i32::MIN),
        ] {
            let mut cursor = 0;
            assert_eq!(sleb(&dex(&bytes), &mut cursor).unwrap(), expected);
            assert_eq!(cursor, 5);
        }
        for last in [0x08, 0x10, 0x70, 0x77, 0x80, 0xff] {
            let bytes = [0x80, 0x80, 0x80, 0x80, last, 0];
            assert!(sleb(&dex(&bytes), &mut 0).is_err());
        }
        assert!(sleb(&dex(&[0x80]), &mut 0).is_err());
    }

    #[test]
    fn allocation_budget_includes_repeated_descriptor_expansion() {
        let bytes = fixture(2, &ONE, &[1, 1, 0, 1]);
        let d = dex(&bytes);
        let mut budget = 9;
        assert_eq!(catch_type(&d, 0, &mut budget).unwrap(), "LE;");
        assert!(catch_type(&d, 0, &mut budget).is_err());
        assert!(reserve::<TryRange>(1, &mut budget).is_err());
        assert!(reserve::<Handler>(usize::MAX, &mut budget).is_err());
    }
}
