//! DEX int instructions, exercised through the normal instruction decoder.
use super::*;
use Register::{Reference, Uninitialized, Word};

fn expect(units: &[u16], mut registers: [Register; 3], destination: usize, result: u32) {
    let mut code = units.to_vec();
    code.push(0x000e);
    let m = method(3, &code);
    let mut f = frame(&m);
    f.registers.copy_from_slice(&registers);
    f.run().unwrap();
    registers[destination] = Word(result);
    assert_eq!(f.registers, registers, "{units:x?}");
}

fn reject(code: &[u16], registers: [Register; 3]) {
    let m = method(3, code);
    let mut f = frame(&m);
    f.registers.copy_from_slice(&registers);
    let err = f.run().expect_err("invalid integer operation succeeded");
    assert!(
        !matches!(err, Error::UnsupportedJavaBytecode { .. }),
        "{code:x?}"
    );
    assert_eq!(f.registers, registers, "{code:x?}");
}

#[test]
fn unary_and_narrowing_instructions_truncate_before_extending() {
    for (opcode, input, expected) in [
        (0x7b, 7, 0xffff_fff9),
        (0x7b, 0x8000_0000, 0x8000_0000),
        (0x7c, 0x89ab_cdef, 0x7654_3210),
        (0x8d, 0x1234_0080, 0xffff_ff80),
        (0x8d, 0xabcd_ff7f, 0x7f),
        (0x8e, 0xabcd_8123, 0x8123),
        (0x8f, 0xabcd_8123, 0xffff_8123),
        (0x8f, 0xffff_7fff, 0x7fff),
    ] {
        let registers = [Uninitialized, Word(input), Reference(2)];
        // 12x reads v1 and can overwrite that same register.
        expect(&[0x1000 | opcode], registers, 0, expected);
        expect(&[0x1100 | opcode], registers, 1, expected);
    }
}

#[test]
fn three_register_and_two_address_forms_agree_on_overflow_signs_and_shift_masks() {
    for (opcode, lhs, rhs, expected) in [
        (0x90, 0x7fff_ffff, 1, 0x8000_0000),
        (0x91, 0x8000_0000, 1, 0x7fff_ffff),
        (0x92, 0x4000_0001, 4, 4),
        (0x93, 0xffff_ffef, 5, 0xffff_fffd), // -17 / 5 = -3
        (0x94, 0xffff_ffef, 5, 0xffff_fffe), // -17 % 5 = -2
        (0x93, 17, 0xffff_fffb, 0xffff_fffd),
        (0x94, 17, 0xffff_fffb, 2),
        (0x93, 0x8000_0000, u32::MAX, 0x8000_0000),
        (0x94, 0x8000_0000, u32::MAX, 0),
        (0x95, 0xaaaa_5555, 0xcccc_3333, 0x8888_1111),
        (0x96, 0xaaaa_5555, 0xcccc_3333, 0xeeee_7777),
        (0x97, 0xaaaa_5555, 0xcccc_3333, 0x6666_6666),
        (0x98, 0x8000_0001, 33, 2),
        (0x98, 0x8123_4567, 32, 0x8123_4567),
        (0x99, 0x8000_0002, 33, 0xc000_0001),
        (0x9a, 0x8000_0002, 33, 0x4000_0001),
        (0x99, 0x8000_0002, u32::MAX, u32::MAX),
        (0x9a, 0x8000_0002, u32::MAX, 1),
    ] {
        let registers = [Word(0xdead_beef), Word(lhs), Word(rhs)];
        // 23x v0/v1/v2, v1, v2 must read both inputs before writing either.
        for dest in 0_u16..3 {
            expect(
                &[(dest << 8) | opcode, 0x0201],
                registers,
                usize::from(dest),
                expected,
            );
        }
        expect(&[0x2100 | (opcode + 0x20)], registers, 1, expected);
    }
    expect(&[0x11b1], [Uninitialized, Word(17), Uninitialized], 1, 0);
}

#[test]
fn literal_forms_sign_extend_and_reverse_only_the_subtraction() {
    let registers = [Uninitialized, Word(19), Reference(9)];
    // v1 is 19, the signed literal is -3. rsub must compute -3 - 19.
    for (opcode, expected) in [
        (0xd0, 16_i32),
        (0xd1, -22),
        (0xd2, -57),
        (0xd3, -6),
        (0xd4, 1),
        (0xd5, 17),
        (0xd6, -1),
        (0xd7, -18),
    ] {
        expect(&[0x1000 | opcode, 0xfffd], registers, 0, expected as u32);
        expect(&[opcode + 8, 0xfd01], registers, 0, expected as u32);
    }
    // Minimum literals and aliased destinations in 22s and 22b.
    expect(&[0x11d0, 0x8000], registers, 1, 0xffff_8013);
    expect(&[0x01d8, 0x8001], registers, 1, 0xffff_ff93);
    let min = [Word(7), Word(0x8000_0000), Uninitialized];
    for (opcode, expected) in [(0xd3, 0x8000_0000), (0xd4, 0)] {
        expect(&[0x1000 | opcode, 0xffff], min, 0, expected);
        expect(&[opcode + 8, 0xff01], min, 0, expected);
    }
}

#[test]
fn lit8_shifts_use_five_bits_and_byte_register_indices_are_unsigned() {
    let registers = [Uninitialized, Word(0x8000_0001), Uninitialized];
    for (opcode, expected) in [(0xe0, 0x8000_0000), (0xe1, u32::MAX), (0xe2, 1)] {
        expect(&[opcode, 0xff01], registers, 0, expected);
    }
    expect(&[0xe0, 0x2101], registers, 0, 2);
    expect(&[0xe2, 0x2001], registers, 0, 0x8000_0001);
    // add-int v255, v254, v253 then add-int/lit8 v128, v255, #-1
    let m = method(256, &[0xff90, 0xfdfe, 0x80d8, 0xffff, 0x000e]);
    let mut f = frame(&m);
    f.registers[254] = Word(7);
    f.registers[253] = Word(5);
    f.run().unwrap();
    assert_eq!(f.get(255).unwrap(), Word(12));
    assert_eq!(f.get(128).unwrap(), Word(11));
}

#[test]
fn zero_divisors_never_publish_quotients_or_remainders() {
    let registers = [Word(0xfeed_face), Word(37), Word(0)];
    for opcode in [0x93, 0x94] {
        reject(&[opcode, 0x0201, 0x000e], registers);
        reject(&[0x2100 | (opcode + 0x20), 0x000e], registers);
        reject(&[0x1000 | (opcode + 0x40), 0, 0x000e], registers);
        reject(&[opcode + 0x48, 1, 0x000e], registers);
    }
}

#[test]
fn invalid_register_kinds_indices_and_truncated_operands_never_write() {
    for bad in [Uninitialized, Reference(0), Reference(8)] {
        let registers = [Word(99), bad, Word(3)];
        reject(&[0x107b, 0x000e], registers);
        reject(&[0x0090, 0x0201, 0x000e], registers);
        reject(&[0x0091, 0x0102, 0x000e], registers);
        reject(&[0x21b2, 0x000e], registers);
        reject(&[0x12b2, 0x000e], registers);
        reject(&[0x10d1, 1, 0x000e], registers);
        reject(&[0x00e2, 0x0301, 0x000e], registers);
    }
    let registers = [Word(99), Word(5), Word(3)];
    for code in [
        &[0x307b, 0x000e][..],
        &[0x138d, 0x000e],
        &[0x0390, 0x0201, 0x000e],
        &[0x0090, 0x0301, 0x000e],
        &[0x31b0, 0x000e],
        &[0x30d1, 1, 0x000e],
        &[0x00d8, 3, 0x000e],
        &[0x0090],
        &[0x10d0],
        &[0x00d8],
    ] {
        reject(code, registers);
    }
}
