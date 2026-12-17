use super::{parse, NONE};
use crate::axml::pool_tests::pool;

fn document(attrs: &[[u32; 5]], close: u32) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut strings = Vec::new();
    for s in [
        "key",
        "defaultValue",
        "android",
        "http://schemas.android.com/apk/res/android",
        "Root",
        "Child",
        "example",
    ] {
        offsets.push(strings.len() as u32);
        strings.extend([s.len() as u8; 2]);
        strings.extend_from_slice(s.as_bytes());
        strings.push(0);
    }
    strings.resize(strings.len().next_multiple_of(4), 0);
    let mut bytes = vec![3, 0, 8, 0, 0, 0, 0, 0];
    bytes.extend(pool(0x100, &offsets, &strings, false));
    let count = attrs.len() as u32;
    let mut chunks = vec![
        0x0008_0180,
        16,
        0x0101_01e8,
        0x0101_01ed,
        0x0010_0100,
        24,
        1,
        NONE,
        2,
        3,
        0x0010_0102,
        36,
        1,
        NONE,
        NONE,
        4,
        0x0014_0014,
        0,
        0,
        0x0010_0102,
        36 + 20 * count,
        2,
        NONE,
        NONE,
        5,
        0x0014_0014,
        count,
        0,
    ];
    chunks.extend(attrs.iter().flatten().copied());
    chunks.extend([
        0x0010_0103,
        24,
        2,
        NONE,
        NONE,
        close,
        0x0010_0103,
        24,
        3,
        NONE,
        NONE,
        4,
        0x0010_0101,
        24,
        3,
        NONE,
        2,
        3,
    ]);
    bytes.extend(chunks.into_iter().flat_map(u32::to_le_bytes));
    let len = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

const KEY: [u32; 5] = [3, 0, 6, 0x0300_0008, 6];

#[test]
fn element_order_namespace_and_compiled_types_survive_decoding() {
    for (kind, data) in [(0x10, 14), (0x12, u32::MAX), (1, 0x7f09_0017)] {
        let xml = document(&[KEY, [3, 1, NONE, (kind << 24) | 8, data]], 5);
        let document = parse(&xml).unwrap();
        assert_eq!(document.name_indices, [4, 5]);
        assert_eq!(document.strings[4], "Root");
        assert_eq!(document.strings[5], "Child");
        let nodes = document.elements;
        assert_eq!(
            document.strings[nodes[1].attributes[0].data as usize],
            "example"
        );
        assert_eq!(nodes.len(), 2);
        assert_eq!((nodes[0].depth, nodes[0].name.as_str()), (0, "Root"));
        assert_eq!((nodes[1].depth, nodes[1].name.as_str()), (1, "Child"));
        let attrs = &nodes[1].attributes;
        assert_eq!(attrs[0].id, Some(0x0101_01e8));
        assert_eq!(attrs[0].text.as_deref(), Some("example"));
        assert_eq!(
            attrs[0].namespace.as_deref(),
            Some("http://schemas.android.com/apk/res/android")
        );
        assert_eq!((attrs[1].kind, attrs[1].data), (kind as u8, data));
        assert!(attrs[1].text.is_none());
    }
}

#[test]
fn malformed_structure_duplicate_fields_and_invalid_values_are_rejected() {
    assert!(parse(&document(&[KEY, KEY], 5)).is_err());
    assert!(parse(&document(&[KEY], 4)).is_err());
    for (index, value) in [(0, 2), (1, 99), (2, 99), (3, 0x0301_0008), (4, 99)] {
        let mut bad = KEY;
        bad[index] = value;
        assert!(parse(&document(&[bad], 5)).is_err());
    }
    let xml = document(&[KEY], 5);
    for end in (8..xml.len()).step_by(4) {
        let mut short = xml[..end].to_vec();
        short[4..8].copy_from_slice(&(end as u32).to_le_bytes());
        assert!(parse(&short).is_err());
    }
}
