//! DEX signed 64-bit integer instructions. ART `android-16.0.0_r1`
//! `runtime/interpreter/interpreter_switch_impl-inl.h` and
//! `interpreter_common.h` (`DoLongDivide`, `DoLongRemainder`).
use super::{Arithmetic, Frame, Register};
use crate::Error;
use std::cmp::Ordering;

impl Frame<'_> {
    pub(super) fn long_op(&mut self, instruction: u16) -> Result<Arithmetic, Error> {
        let opcode = instruction as u8;
        let a = usize::from((instruction >> 8) & 15);
        let b = usize::from(instruction >> 12);
        let (op, destination, left, right, width) = match opcode {
            0x7d | 0x7e | 0x81 | 0x84 => {
                match opcode {
                    0x7d => self.set_wide(a, self.wide(b)?.wrapping_neg())?,
                    0x7e => self.set_wide(a, !self.wide(b)?)?,
                    0x81 => self.set_wide(a, i64::from(self.word(b)? as i32) as u64)?,
                    _ => self.set(a, Register::Word(self.wide(b)? as u32))?,
                }
                return Ok(Arithmetic::Advance(1));
            }
            0x31 | 0x9b..=0xa5 => {
                let inputs = self.unit(1)?;
                (
                    opcode,
                    usize::from(instruction >> 8),
                    usize::from(inputs & 255),
                    usize::from(inputs >> 8),
                    2,
                )
            }
            // 12x /2addr operations correspond to the 23x opcodes 0x20 earlier.
            0xbb..=0xc5 => (opcode - 0x20, a, a, b, 1),
            _ => return Err(self.unsupported(opcode)),
        };

        // Validate the destination before arithmetic. Read both sources before
        // publishing either half: a wide destination may overlap either input.
        if destination + usize::from(op != 0x31) >= self.registers.len() {
            return Err(self.invalid("long instruction destination out of bounds"));
        }
        let lhs = self.wide(left)? as i64;
        let result = if op >= 0xa3 {
            let distance = self.word(right)? & 63;
            match op {
                0xa3 => lhs << distance,
                0xa4 => lhs >> distance,
                _ => ((lhs as u64) >> distance) as i64,
            }
        } else {
            let rhs = self.wide(right)? as i64;
            match op {
                0x31 => {
                    let comparison = match lhs.cmp(&rhs) {
                        Ordering::Less => u32::MAX,
                        Ordering::Equal => 0,
                        Ordering::Greater => 1,
                    };
                    self.set(destination, Register::Word(comparison))?;
                    return Ok(Arithmetic::Advance(width));
                }
                0x9b => lhs.wrapping_add(rhs),
                0x9c => lhs.wrapping_sub(rhs),
                0x9d => lhs.wrapping_mul(rhs),
                0x9e | 0x9f if rhs == 0 => {
                    return Ok(Arithmetic::DivideByZero);
                }
                // Java's MIN / -1 is MIN and MIN % -1 is zero.
                0x9e => lhs.wrapping_div(rhs),
                0x9f => lhs.wrapping_rem(rhs),
                0xa0 => lhs & rhs,
                0xa1 => lhs | rhs,
                0xa2 => lhs ^ rhs,
                _ => return Err(self.unsupported(opcode)),
            }
        };
        self.set_wide(destination, result as u64)?;
        Ok(Arithmetic::Advance(width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::MethodRef;
    use droidvm_apk::dex::{Code, Method};
    use Register::{Reference, Uninitialized, Word};

    fn run(units: &[u16], regs: &mut [Register]) -> Result<(), Error> {
        let method = Method {
            name: "longOps".into(),
            descriptor: "()V".into(),
            access_flags: 9,
            code: Some(Code {
                registers: regs.len() as u16,
                incoming: 0,
                outgoing: 0,
                tries: 0,
                exceptions: None,
                units: units.to_vec(),
            }),
        };
        let mut frame = Frame {
            class: "Example".into(),
            method: MethodRef::Borrowed(&method),
            source: None,
            registers: regs.to_vec(),
            pc: 0,
            pending_result: None,
            constructor: None,
        };
        let result = frame.run();
        regs.copy_from_slice(&frame.registers);
        result
    }

    fn pair(value: i64) -> [Register; 2] {
        [Word(value as u32), Word((value >> 32) as u32)]
    }

    #[test]
    fn arithmetic_bitwise_division_and_remainder_match_both_encodings() {
        for (opcode, left, right, expected) in [
            (0x9b, i64::MAX, 1, i64::MIN),
            (0x9c, i64::MIN, 1, i64::MAX),
            (0x9d, i64::MAX, 2, -2),
            (0x9e, -17, 5, -3),
            (0x9e, 17, -5, -3),
            (0x9f, -17, 5, -2),
            (0x9f, 17, -5, 2),
            (0x9e, i64::MIN, -1, i64::MIN),
            (0x9f, i64::MIN, -1, 0),
            (0xa0, -1, i64::MIN, i64::MIN),
            (0xa1, i64::MIN, 3, i64::MIN + 3),
            (0xa2, -1, i64::MIN, i64::MAX),
        ] {
            let mut original = [Uninitialized; 4];
            original[..2].copy_from_slice(&pair(left));
            original[2..].copy_from_slice(&pair(right));
            // The 23x destination v1:v2 overlaps both input pairs.
            let mut regs = original;
            run(&[0x0100 | opcode, 0x0200, 0x0e], &mut regs).unwrap();
            assert_eq!(regs[1..3], pair(expected), "opcode {opcode:x}");
            assert_eq!(regs[0], original[0]);
            assert_eq!(regs[3], original[3]);
            regs = original;
            run(&[0x2000 | (opcode + 0x20), 0x0e], &mut regs).unwrap();
            assert_eq!(regs[..2], pair(expected), "opcode {opcode:x}/2addr");
            assert_eq!(regs[2..], pair(right));
        }
    }

    #[test]
    fn shifts_mask_a_single_word_and_distinguish_arithmetic_from_logical() {
        for (opcode, input, distance, expected) in [
            (0xa3, 1, 63, i64::MIN),
            (0xa3, -2, 64, -2),
            (0xa4, i64::MIN, 65, -(1_i64 << 62)),
            (0xa4, i64::MIN, u32::MAX, -1),
            (0xa5, i64::MIN, u32::MAX, 1),
            (0xa5, -1, 1, i64::MAX),
        ] {
            let [lo, hi] = pair(input);
            let mut regs = [lo, hi, Word(distance)];
            run(&[0x0100 | opcode, 0x0200, 0x0e], &mut regs).unwrap();
            assert_eq!(regs[1..], pair(expected));
            regs = [lo, hi, Word(distance)];
            run(&[0x2000 | (opcode + 0x20), 0x0e], &mut regs).unwrap();
            assert_eq!(regs[..2], pair(expected));
            assert_eq!(regs[2], Word(distance));
        }
    }

    #[test]
    fn conversions_and_unary_operations_allow_overlapping_pairs() {
        let mut regs = [Uninitialized, Word(0x8000_0001)];
        run(&[0x1081, 0x0e], &mut regs).unwrap(); // int-to-long v0, v1
        assert_eq!(regs, [Word(0x8000_0001), Word(u32::MAX)]);
        run(&[0x0184, 0x0e], &mut regs).unwrap(); // long-to-int v1, v0
        assert_eq!(regs[1], Word(0x8000_0001));
        let mut regs = [Word(0), Word(0x8000_0000), Uninitialized];
        run(&[0x017d, 0x0e], &mut regs).unwrap();
        assert_eq!(regs[1..], pair(i64::MIN));
        run(&[0x107e, 0x0e], &mut regs).unwrap();
        assert_eq!(regs[..2], pair(i64::MAX));
        run(&[0x007d, 0x0e], &mut regs).unwrap();
        assert_eq!(regs[..2], pair(-i64::MAX));
    }

    #[test]
    fn high_halves_cross_encoding_limits_and_operands_are_relative_to_pc() {
        let mut regs = [Uninitialized; 257];
        regs[15..17].copy_from_slice(&pair(1_i64 << 32));
        regs[255..].copy_from_slice(&pair(-1));
        run(
            &[
                0xffbb, // add-long/2addr v15, v15
                0xff9b, 0xff0f, // add-long v255, v15, v255
                0x0e,
            ],
            &mut regs,
        )
        .unwrap();
        assert_eq!(regs[15..17], pair(2_i64 << 32));
        assert_eq!(regs[255..], pair((2_i64 << 32) - 1));
        assert_eq!(regs[0], Uninitialized);
    }

    #[test]
    fn signed_comparison_reads_both_pairs_before_a_single_high_register_write() {
        for (left, right, expected) in [
            (i64::MIN, i64::MAX, u32::MAX),
            (i64::MAX, i64::MIN, 1),
            (-7, -7, 0),
        ] {
            let mut regs = [Uninitialized; 256];
            regs[252..254].copy_from_slice(&pair(left));
            regs[254..].copy_from_slice(&pair(right));
            run(&[0xff31, 0xfefc, 0x0e], &mut regs).unwrap();
            assert_eq!(regs[255], Word(expected));
            assert_eq!(regs[254], pair(right)[0]);
        }
    }

    #[test]
    fn division_by_zero_does_not_publish_a_value() {
        for opcode in [0x9e, 0x9f] {
            let original = [Word(17), Word(0), Word(0), Word(0)];
            let mut regs = original;
            for units in [
                vec![0x0100 | opcode, 0x0200, 0x0e],
                vec![0x2000 | (opcode + 0x20), 0x0e],
            ] {
                assert!(matches!(
                    run(&units, &mut regs),
                    Err(Error::JavaLinkingUnavailable(message)) if message.contains("ArithmeticException")
                ));
                assert_eq!(regs, original);
            }
        }
    }

    #[test]
    fn rejected_registers_and_truncation_preserve_all_words() {
        for units in [
            vec![0x039b, 0x0000, 0x0e], // partial destination
            vec![0x009b, 0x0300, 0x0e], // partial source
            vec![0x009c, 0x0200, 0x0e], // reference in pair
            vec![0x209b],               // missing 23x operands
            vec![0x20c5, 0x0e],         // reference shift count
            vec![0x3081, 0x0e],         // uninitialized int
            vec![0x0381, 0x0e],         // valid word source but incomplete destination
            vec![0x207d, 0x0e],         // non-word wide unary operand
        ] {
            let original = [Word(0x1234), Word(0xabcd), Reference(1), Uninitialized];
            let mut regs = original;
            assert!(matches!(
                run(&units, &mut regs),
                Err(Error::InvalidJavaBytecode { .. })
            ));
            assert_eq!(regs, original);
        }
    }
}
