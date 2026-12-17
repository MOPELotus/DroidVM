// DEX 35c and 3rc filled-new-array. invocation_source puts the type at index 3.
use super::*;
use crate::{java::arrays, Engine};
use Register::{Reference, Uninitialized, Word};

fn run(e: &mut Engine, descriptor: &str, op: u16, args: u16, registers: &[Register]) -> u64 {
    let source = invocation_source(descriptor);
    // No outgoing call slots are needed. Reuse v0 after the input reads.
    let mut m = method(registers.len() as u16, &[op, 3, args, 0x000c, 0x0011]);
    m.name = "filled".into();
    m.descriptor = format!("(){descriptor}");
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(&source));
    f.registers.copy_from_slice(registers);
    let Returned::Reference(array) = f.run_with_engine(Some(e)).unwrap() else {
        panic!("expected array result");
    };
    assert_eq!(f.registers[0], Reference(array));
    assert_eq!(f.registers[1..], registers[1..]);
    assert_eq!(f.pending_result, None);
    assert_eq!(arrays::descriptor(e, array), Some(descriptor));
    array
}

#[test]
fn packed_int_uses_all_five_registers_in_cdefg_order_and_preserves_bits() {
    let mut e = Engine::new().unwrap();
    let inputs = [0x89ab_cdef, 0, u32::MAX, 0x8000_0000, 0x0123_4567];
    // filled-new-array {v3, v0, v2, v1, v4}, [I
    let array = run(&mut e, "[I", 0x5424, 0x1203, &inputs.map(Word));
    let expected = [3, 0, 2, 1, 4].map(|i| inputs[i].to_le_bytes());
    assert_eq!(
        arrays::primitive_bytes(&e, array).unwrap(),
        expected.concat()
    );
}

#[test]
fn range_can_read_more_than_five_references_above_v15_and_both_null_forms() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("sample").unwrap();
    let row = arrays::allocate(&mut e, "Example", "[B", 2).unwrap();
    let mirror = e.intern_class("java/lang/Object").unwrap();
    let mut regs = [Uninitialized; 22];
    regs[16..].copy_from_slice(&[
        Reference(text),
        Word(0),
        Reference(row),
        Reference(0),
        Reference(mirror),
        Reference(text),
    ]);
    let array = run(&mut e, "[Ljava/lang/Object;", 0x0625, 16, &regs);
    assert_eq!(arrays::length(&e, array).unwrap(), 6);
    for (i, value) in [text, 0, row, 0, mirror, text].into_iter().enumerate() {
        assert_eq!(arrays::get_reference(&e, array, i as i32).unwrap(), value);
    }
}

#[test]
fn packed_nested_array_keeps_row_identity_and_range_int_allows_overlap() {
    let mut e = Engine::new().unwrap();
    let row = run(&mut e, "[I", 0x0225, 0, &[Word(7), Word(9)]);
    assert_eq!(
        arrays::primitive_bytes(&e, row).unwrap(),
        &[7, 0, 0, 0, 9, 0, 0, 0]
    );
    let outer = run(&mut e, "[[I", 0x3024, 0x0010, &[Reference(row), Word(0)]);
    assert_eq!(arrays::length(&e, outer).unwrap(), 3);
    for (i, value) in [row, 0, row].into_iter().enumerate() {
        assert_eq!(arrays::get_reference(&e, outer, i as i32).unwrap(), value);
    }
}

#[test]
fn zero_count_produces_distinct_empty_arrays_without_reading_v0() {
    let mut e = Engine::new().unwrap();
    for descriptor in ["[I", "[Ljava/lang/String;"] {
        let packed = run(&mut e, descriptor, 0x0024, 0, &[Uninitialized]);
        let range = run(&mut e, descriptor, 0x0025, 0, &[Uninitialized]);
        assert_ne!(packed, range);
        for id in [packed, range] {
            assert_eq!(arrays::length(&e, id).unwrap(), 0);
        }
    }
}

fn reject(e: &mut Engine, descriptor: &str, units: &[u16], registers: &[Register]) {
    let source = invocation_source(descriptor);
    let m = method(registers.len() as u16, units);
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(&source));
    f.registers.copy_from_slice(registers);
    assert!(
        f.filled_new_array(e, units[0]).is_err(),
        "{descriptor} {units:x?}"
    );
    assert_eq!(f.registers, registers);
    assert_eq!(f.pending_result, None);
}

#[test]
fn unsupported_components_and_incompatible_values_never_publish_a_result() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("value").unwrap();
    let bytes = arrays::allocate(&mut e, "Example", "[B", 1).unwrap();
    for op in [0x2024, 0x0225] {
        let args = if op == 0x2024 { 0x0010 } else { 0 };
        let units = [op, 3, args];
        for descriptor in [
            "[J",
            "[D",
            "[F",
            "[C",
            "[S",
            "[B",
            "[Z",
            "I",
            "Ljava/lang/Object;",
        ] {
            reject(&mut e, descriptor, &units, &[Word(0), Word(1)]);
        }
        reject(&mut e, "[I", &units, &[Word(42), Reference(0)]);
        reject(&mut e, "[I", &units, &[Word(42), Uninitialized]);
        reject(
            &mut e,
            "[Ljava/lang/String;",
            &units,
            &[Reference(text), Word(1)],
        );
        reject(
            &mut e,
            "[Ljava/lang/String;",
            &units,
            &[Reference(text), Reference(bytes)],
        );
        reject(&mut e, "[[I", &units, &[Word(0), Reference(bytes)]);
    }
}

#[test]
fn malformed_indices_register_windows_and_truncated_operands_are_rejected() {
    let mut e = Engine::new().unwrap();
    for units in [
        &[0x1024][..],
        &[0x1024, 3],
        &[0x0125],
        &[0x0125, 3],
        &[0x1024, 4, 0], // nonexistent type ID
        &[0x0125, 0xffff, 0],
        &[0x6024, 3, 0], // 35c has at most five slots
        &[0x1024, 3, 2], // v2 outside the frame
        &[0x5224, 3, 0], // fifth register v2
        &[0x0225, 3, 1], // v1..v2 crosses the end
        &[0x0225, 3, 0xffff],
    ] {
        reject(&mut e, "[I", units, &[Word(1), Word(2)]);
    }
}

#[test]
fn only_immediate_move_result_object_consumes_the_array() {
    let mut e = Engine::new().unwrap();
    let source = invocation_source("[I");
    for tail in [
        &[0x000a, 0x000e][..],     // move-result
        &[0x000b, 0x000e],         // move-result-wide
        &[0, 0x000c, 0x000e],      // delayed move-result-object
        &[0x000c, 0x010c, 0x000e], // already consumed
    ] {
        let mut units = vec![0x0125, 3, 0];
        units.extend_from_slice(tail);
        let m = method(2, &units);
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[0] = Word(42);
        assert!(matches!(
            f.run_with_engine(Some(&mut e)),
            Err(Error::InvalidJavaBytecode { pc: 3 | 4, .. })
        ));
    }
}
