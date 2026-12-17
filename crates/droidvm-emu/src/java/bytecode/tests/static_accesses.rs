use super::super::dex_static_field_accesses;

#[test]
fn reports_each_static_opcode_once_even_with_opcode_like_operands() {
    let mut units = vec![0x005f, 0x0069, 0x006e, 0x0067, 0x0062];
    let mut expected = Vec::new();
    for opcode in 0x60u8..=0x6d {
        expected.push((units.len(), opcode, 0xab69));
        units.extend([0x1200 | u16::from(opcode), 0xab69]);
    }
    assert_eq!(dex_static_field_accesses(&units).unwrap(), expected);
}

#[test]
fn ignores_constants_and_all_three_payload_formats() {
    let units = [
        0x0014, 0x0069, 0x1234, // const v0 with an apparent sput-object
        0x000e, // return-void
        0x0100, 1, 0x0069, 0x1234, 0x0069, 0x1234, // packed-switch
        0x0200, 1, 0x0069, 0x1234, 0x0069, 0x1234, // sparse-switch
        0x0300, 2, 2, 0, 0x0069, 0x1234, // fill-array-data
        0x0169, 0x1234, // unreachable but structurally real
    ];
    assert_eq!(
        dex_static_field_accesses(&units).unwrap(),
        [(22, 0x69, 0x1234)]
    );
}

#[test]
fn rejects_invalid_layout_instead_of_returning_partial_results() {
    for tail in [&[0x0069][..], &[0x0300, 2, 2, 0, 0x0069], &[0xff28]] {
        let mut units = vec![0x0062, 0x0069];
        units.extend_from_slice(tail);
        assert_eq!(dex_static_field_accesses(&units).unwrap_err().0, 2);
    }
}
