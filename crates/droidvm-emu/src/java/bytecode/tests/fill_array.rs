//! Synthetic fill-array-data instructions and 16-bit payload units.
use super::*;
use crate::{java::arrays, Engine};

fn execute(engine: &mut Engine, target: Register, units: &[u16]) -> Result<Returned, Error> {
    let m = method(2, units);
    let mut f = frame(&m);
    f.registers[1] = target;
    let result = f.run_with_engine(Some(engine));
    assert_eq!(f.registers[1], target);
    result
}

fn forward(payload: &[u16]) -> Vec<u16> {
    // fill-array-data v1, +4; return-void; payload
    let mut units = vec![0x0126, 4, 0, 0x000e];
    units.extend_from_slice(payload);
    units
}

#[test]
fn fill_preserves_little_endian_bits_for_all_primitive_components() {
    let mut engine = Engine::new().unwrap();
    // Include the high sign bit, an isolated UTF-16 surrogate and FP NaN payloads.
    let cases: &[(&str, &[u16], &[u8])] = &[
        ("[Z", &[1, 2, 0, 0x0100], &[0, 1]),
        ("[Z", &[1, 2, 0, 0xff02], &[2, 255]),
        ("[B", &[1, 2, 0, 0xff80], &[0x80, 0xff]),
        ("[C", &[2, 1, 0, 0xd834], &[0x34, 0xd8]),
        ("[S", &[2, 1, 0, 0x807f], &[0x7f, 0x80]),
        ("[I", &[4, 1, 0, 0x0123, 0x89ab], &[0x23, 1, 0xab, 0x89]),
        ("[F", &[4, 1, 0, 0xbcde, 0x7fc1], &[0xde, 0xbc, 0xc1, 0x7f]),
        (
            "[J",
            &[8, 1, 0, 0x0123, 0x4567, 0x89ab, 0xcdef],
            &[0x23, 1, 0x67, 0x45, 0xab, 0x89, 0xef, 0xcd],
        ),
        (
            "[D",
            &[8, 1, 0, 0x7654, 0x3210, 0xfedc, 0x7ff8],
            &[0x54, 0x76, 0x10, 0x32, 0xdc, 0xfe, 0xf8, 0x7f],
        ),
    ];
    for &(descriptor, body, expected) in cases {
        let id = arrays::allocate(&mut engine, "Example", descriptor, i32::from(body[1])).unwrap();
        let mut payload = vec![0x0300];
        payload.extend_from_slice(body);
        let result = execute(&mut engine, Register::Reference(id), &forward(&payload)).unwrap();
        assert_eq!(result, Returned::Void);
        assert_eq!(
            arrays::primitive_bytes(&engine, id).unwrap(),
            expected,
            "{descriptor}"
        );
    }
}

#[test]
fn odd_byte_payload_does_not_copy_padding_or_clear_the_remaining_elements() {
    let mut engine = Engine::new().unwrap();
    let id = arrays::allocate(&mut engine, "Example", "[B", 4).unwrap();
    for payload in [
        &[0x0300, 1, 4, 0, 0x1122, 0xaabb][..],
        &[0x0300, 1, 3, 0, 0x3412, 0x0056],
        &[0x0300, 1, 0, 0],
    ] {
        execute(&mut engine, Register::Reference(id), &forward(payload)).unwrap();
    }
    assert_eq!(
        arrays::primitive_bytes(&engine, id).unwrap(),
        &[0x12, 0x34, 0x56, 0xaa]
    );
}

#[test]
fn backward_offset_is_signed_and_relative_to_the_fill_instruction() {
    let mut engine = Engine::new().unwrap();
    let id = arrays::from_chars(&mut engine, "Example", &[0, 0, 0xbeef]).unwrap();
    let units = [
        0x0029, 8, // goto/16 pc 8, skipping the payload at pc 2
        0x0300, 2, 2, 0, 0x1234, 0xabcd, 0x0126, 0xfffa, 0xffff, // fill-array-data v1, -6
        0x000e,
    ];
    execute(&mut engine, Register::Reference(id), &units).unwrap();
    assert_eq!(arrays::get_char(&engine, id, 0).unwrap(), 0x1234);
    assert_eq!(arrays::get_char(&engine, id, 1).unwrap(), 0xabcd);
    assert_eq!(arrays::get_char(&engine, id, 2).unwrap(), 0xbeef);
}

#[test]
fn invalid_payloads_and_destinations_never_change_the_array() {
    let mut engine = Engine::new().unwrap();
    let id = arrays::from_chars(&mut engine, "Example", &[0xdead, 0xbeef]).unwrap();
    for units in [
        forward(&[0x0100, 0, 0, 0]),           // packed-switch, not array data
        forward(&[0x0400, 2, 1, 0, 1]),        // unknown marker
        forward(&[0x0300, 3, 1, 0, 1, 2]),     // unsupported element width
        forward(&[0x0300, 1, 2, 0, 0x1234]),   // wrong component width
        forward(&[0x0300, 2, 3, 0, 1, 2, 3]),  // too many elements
        forward(&[0x0300, 2, 2, 0, 1]),        // missing last element
        forward(&[0x0300, 2, 1]),              // missing upper word of count
        forward(&[0x0300, 2, 1, 1, 1]),        // upper word must be counted
        forward(&[0x0300, 8, 0xffff, 0xffff]), // extreme data length
        vec![0x0126, 4],                       // truncated instruction
        vec![0x0126, 0, 0, 0x000e],            // instruction, not a payload
        vec![0x0126, 5, 0, 0x000e, 0, 0x0300, 2, 1, 0, 1], // unaligned
        vec![0x0126, 4, 0, 0x000e],            // just beyond method
        vec![0x0126, 0, 0x8000, 0x000e],       // i32::MIN
        vec![0x0126, 4, 1, 0x000e, 0x0300, 2, 1, 0, 1], // upper offset word matters
        vec![0x0226, 4, 0, 0x000e, 0x0300, 2, 1, 0, 1], // out-of-range v2
        // A plausible marker inside another payload is not a payload boundary.
        vec![0x0126, 8, 0, 0x000e, 0x0300, 2, 5, 0, 0x0300, 2, 1, 0, 1],
    ] {
        assert!(
            execute(&mut engine, Register::Reference(id), &units).is_err(),
            "{units:x?}"
        );
        assert_eq!(
            arrays::primitive_bytes(&engine, id).unwrap(),
            &[0xad, 0xde, 0xef, 0xbe]
        );
    }
}

#[test]
fn null_non_references_and_reference_arrays_are_not_primitive_destinations() {
    let mut engine = Engine::new().unwrap();
    let objects = arrays::allocate(&mut engine, "Example", "[Ljava/lang/Object;", 1).unwrap();
    let nested = arrays::allocate(&mut engine, "Example", "[[I", 1).unwrap();
    let units = forward(&[0x0300, 8, 1, 0, 1, 2, 3, 4]);
    for target in [
        Register::Word(0),
        Register::Reference(0),
        Register::Word(1),
        Register::Uninitialized,
        Register::Reference(objects),
        Register::Reference(nested),
    ] {
        assert!(execute(&mut engine, target, &units).is_err(), "{target:?}");
    }
}
