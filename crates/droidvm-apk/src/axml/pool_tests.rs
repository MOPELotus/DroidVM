//! Synthetic Android binary XML string pools with independent byte offsets.
fn strings(chunk: &[u8], header: usize) -> Result<Vec<String>, ApkError> {
    let mut budget = 1024 * 1024;
    super::strings(chunk, header, &mut budget)
}
use crate::ApkError;

const HEADER: usize = 28;
const UTF8: u32 = 0x100;

fn put(chunk: &mut [u8], offset: usize, value: u32) {
    chunk[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn pool(flags: u32, offsets: &[u32], data: &[u8], styled: bool) -> Vec<u8> {
    let mut chunk = vec![0; HEADER];
    chunk[0..2].copy_from_slice(&1u16.to_le_bytes());
    chunk[2..4].copy_from_slice(&(HEADER as u16).to_le_bytes());
    put(&mut chunk, 8, offsets.len() as u32);
    put(&mut chunk, 12, u32::from(styled));
    put(&mut chunk, 16, flags);
    for offset in offsets {
        chunk.extend_from_slice(&offset.to_le_bytes());
    }
    if styled {
        chunk.extend_from_slice(&0u32.to_le_bytes());
    }
    let start = chunk.len() as u32;
    put(&mut chunk, 20, start);
    chunk.extend_from_slice(data);
    if styled {
        let boundary = chunk.len() as u32;
        put(&mut chunk, 24, boundary);
        // One span for character zero, followed by the end marker.
        chunk.extend_from_slice(&[0; 12]);
        chunk.extend_from_slice(&[0xff; 12]);
    }
    let size = chunk.len() as u32;
    put(&mut chunk, 4, size);
    chunk
}

fn reject(chunk: &[u8]) {
    assert!(matches!(strings(chunk, HEADER), Err(ApkError::Axml(_))));
}

#[test]
fn utf8_pool_counts_utf16_units_even_for_supplementary_characters() {
    let mut data = vec![3, 5];
    data.extend_from_slice("A🦀".as_bytes());
    data.push(0);
    assert_eq!(
        strings(&pool(UTF8, &[0], &data, false), HEADER).unwrap(),
        ["A🦀"]
    );
    // The same text has two scalar values and five encoded bytes.
    for length in [0, 2, 4, 5] {
        data[0] = length;
        reject(&pool(UTF8, &[0], &data, false));
    }
}

#[test]
fn both_extended_utf8_lengths_are_checked() {
    let text = "🦀".repeat(64);
    let mut data = vec![0x80, 0x80, 0x81, 0]; // 128 UTF-16 units, 256 UTF-8 bytes.
    data.extend_from_slice(text.as_bytes());
    data.extend_from_slice(&[0; 4]); // Terminator and alignment.
    let mut chunk = pool(UTF8, &[0], &data, false);
    assert_eq!(strings(&chunk, HEADER).unwrap(), [text]);
    chunk[HEADER + 5] = 0x81;
    reject(&chunk);
}

#[test]
fn string_data_must_follow_both_offset_tables() {
    for styled in [false, true] {
        let mut chunk = pool(UTF8, &[0], &[1, 1, b'A', 0], styled);
        assert_eq!(strings(&chunk, HEADER).unwrap(), ["A"]);
        // Both index words are zero and could masquerade as empty strings.
        put(&mut chunk, 20, HEADER as u32);
        reject(&chunk);
        if styled {
            put(&mut chunk, 20, (HEADER + 4) as u32);
            reject(&chunk);
        }
    }
}

#[test]
fn neither_encoding_may_consume_a_terminator_from_the_style_block() {
    for (flags, data) in [(UTF8, [2, 2, b'A', b'B']), (0, [1, 0, b'A', 0])] {
        reject(&pool(flags, &[0], &data, true));
    }
    let mut chunk = pool(UTF8, &[0], &[1, 1, b'A', 0], true);
    let end = chunk.len() as u32;
    for offset in [32, 36, end + 4, u32::MAX] {
        put(&mut chunk, 24, offset);
        reject(&chunk);
    }
}

#[test]
fn repeated_offsets_preserve_index_order_but_out_of_range_offsets_fail() {
    let data = [1, 1, b'A', 0, 1, 1, b'B', 0];
    let mut chunk = pool(UTF8, &[4, 0, 4], &data, false);
    assert_eq!(strings(&chunk, HEADER).unwrap(), ["B", "A", "B"]);
    for offset in [7, 8, u32::MAX] {
        put(&mut chunk, HEADER + 8, offset);
        reject(&chunk);
    }
    let mut start = pool(UTF8, &[0], &data, false);
    put(&mut start, 20, u32::MAX);
    reject(&start);
    let mut count = pool(UTF8, &[0], &data, false);
    put(&mut count, 8, u32::MAX);
    reject(&count);
}

#[test]
fn repeated_offsets_and_successive_pools_share_one_decode_budget() {
    let chunk = pool(UTF8, &[0, 0], &[1, 1, b'A', 0], false);
    let required = 2 * (std::mem::size_of::<String>() + 1);
    let mut budget = required * 2 - 1;
    assert_eq!(
        super::strings(&chunk, HEADER, &mut budget).unwrap(),
        ["A", "A"]
    );
    assert_eq!(budget, required - 1);
    assert!(super::strings(&chunk, HEADER, &mut budget).is_err());
}
