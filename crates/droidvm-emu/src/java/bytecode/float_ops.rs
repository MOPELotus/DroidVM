//! ART android-16.0.0_r1 runtime/interpreter/interpreter_switch_impl-inl.h
//! lines 972–986, 1313–1381, 1504–1552 and 1660–1708.
use super::{Frame, Register::Word};
use crate::Error;
use std::cmp::Ordering;

fn compare<T: PartialOrd + Copy>(left: T, right: T, nan: u32) -> u32 {
    match left.partial_cmp(&right) {
        Some(Ordering::Less) => u32::MAX,
        Some(Ordering::Equal) => 0,
        Some(Ordering::Greater) => 1,
        None => nan,
    }
}

impl Frame<'_> {
    fn single(&self, i: usize) -> Result<f32, Error> {
        self.word(i).map(f32::from_bits)
    }

    fn double(&self, i: usize) -> Result<f64, Error> {
        self.wide(i).map(f64::from_bits)
    }

    pub(super) fn float_op(&mut self, instruction: u16) -> Result<usize, Error> {
        let op = instruction as u8;
        let a = usize::from((instruction >> 8) & 15);
        let b = usize::from(instruction >> 12);
        let (op, dst, x, y, width) = match op {
            0x2d..=0x30 | 0xa6..=0xaf => {
                let pair = self.unit(1)?;
                (
                    op,
                    usize::from(instruction >> 8),
                    usize::from(pair & 255),
                    usize::from(pair >> 8),
                    2,
                )
            }
            0xc6..=0xcf => (op - 0x20, a, a, b, 1),
            _ => {
                self.convert_float(op, a, b)?;
                return Ok(1);
            }
        };
        match op {
            0x2d..=0x30 => {
                let nan = if op & 1 == 1 { u32::MAX } else { 1 };
                let result = if op <= 0x2e {
                    compare(self.single(x)?, self.single(y)?, nan)
                } else {
                    compare(self.double(x)?, self.double(y)?, nan)
                };
                self.set(dst, Word(result))?;
            }
            0xa6..=0xaa => {
                let (lhs, rhs) = (self.single(x)?, self.single(y)?);
                let value = match op {
                    0xa6 => lhs + rhs,
                    0xa7 => lhs - rhs,
                    0xa8 => lhs * rhs,
                    0xa9 => lhs / rhs,
                    _ => lhs % rhs,
                };
                self.set(dst, Word(value.to_bits()))?;
            }
            0xab..=0xaf => {
                let (lhs, rhs) = (self.double(x)?, self.double(y)?);
                let value = match op {
                    0xab => lhs + rhs,
                    0xac => lhs - rhs,
                    0xad => lhs * rhs,
                    0xae => lhs / rhs,
                    _ => lhs % rhs,
                };
                self.set_wide(dst, value.to_bits())?;
            }
            _ => return Err(self.unsupported(op)),
        }
        Ok(width)
    }

    // Float-to-integer casts truncate toward zero, saturate at the signed
    // bounds and convert NaN to zero, as in ART art_float_to_integral.
    #[expect(clippy::cast_precision_loss)] // DEX requires rounding to the destination format.
    fn convert_float(&mut self, op: u8, a: usize, b: usize) -> Result<(), Error> {
        match op {
            0x7f => self.set(a, Word(self.word(b)? ^ (1 << 31))),
            0x80 => self.set_wide(a, self.wide(b)? ^ (1 << 63)),
            0x82 => self.set(a, Word((self.word(b)? as i32 as f32).to_bits())),
            0x83 => self.set_wide(a, f64::from(self.word(b)? as i32).to_bits()),
            0x85 => self.set(a, Word((self.wide(b)? as i64 as f32).to_bits())),
            0x86 => self.set_wide(a, (self.wide(b)? as i64 as f64).to_bits()),
            0x87 => self.set(a, Word(self.single(b)? as i32 as u32)),
            0x88 => self.set_wide(a, self.single(b)? as i64 as u64),
            0x89 => self.set_wide(a, f64::from(self.single(b)?).to_bits()),
            0x8a => self.set(a, Word(self.double(b)? as i32 as u32)),
            0x8b => self.set_wide(a, self.double(b)? as i64 as u64),
            0x8c => self.set(a, Word((self.double(b)? as f32).to_bits())),
            _ => Err(self.unsupported(op)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::{
        tests::{frame, method},
        Register,
    };

    #[test]
    fn capacity_math_executes_in_one_frame() {
        // Truncate (int) (29 / 0.75f + 1) after both /2addr operations.
        let m = method(
            2,
            &[
                0x0013, 29, 0x0082, 0x0115, 0x3f40, 0x10c9, 0x0115, 0x3f80, 0x10c6, 0x0087, 0x0e,
            ],
        );
        let mut f = frame(&m);
        f.run().unwrap();
        assert_eq!(f.word(0).unwrap(), 39);
    }

    #[test]
    fn arithmetic_reads_both_sources_before_overlapping_writes() {
        for (op, expected) in [
            (0xa6, -2.5_f32),
            (0xa7, -6.5),
            (0xa8, -9.0),
            (0xa9, -2.25),
            (0xaa, -0.5),
        ] {
            for units in [vec![op, 0x0100, 0xe], vec![0x1000 | (op + 0x20), 0xe]] {
                let m = method(2, &units);
                let mut f = frame(&m);
                f.registers = vec![Word((-4.5f32).to_bits()), Word(2f32.to_bits())];
                f.run().unwrap();
                assert_eq!(f.word(0).unwrap(), expected.to_bits());
            }
            for (units, dst) in [
                (vec![0x100 | (op + 5), 0x0200, 0xe], 1),
                (vec![0x2000 | (op + 0x25), 0xe], 0),
            ] {
                let m = method(4, &units);
                let mut f = frame(&m);
                f.set_wide(0, (-4.5f64).to_bits()).unwrap();
                f.set_wide(2, 2f64.to_bits()).unwrap();
                f.run().unwrap();
                assert_eq!(f.wide(dst).unwrap(), f64::from(expected).to_bits());
            }
        }
    }

    #[test]
    fn comparisons_choose_nan_bias_and_treat_signed_zeros_as_equal() {
        for op in 0x2d..=0x30 {
            for (left, right, expected) in [
                (f64::NAN, 0.0, if op % 2 == 1 { u32::MAX } else { 1 }),
                (-0.0, 0.0, 0),
                (2.0, 1.0, 1),
                (-1.0, 1.0, u32::MAX),
            ] {
                let m = method(4, &[op, 0x0200, 0xe]);
                let mut f = frame(&m);
                for (reg, value) in [(0, left), (2, right)] {
                    if op < 0x2f {
                        f.set(reg, Word((value as f32).to_bits())).unwrap();
                    } else {
                        f.set_wide(reg, value.to_bits()).unwrap();
                    }
                }
                f.run().unwrap();
                assert_eq!(f.word(0).unwrap(), expected);
            }
        }
    }

    #[test]
    fn conversion_saturates_and_division_by_negative_zero_is_infinite() {
        let m = method(3, &[0x117f, 0x10c9, 0x0089, 0x028a, 0x008b, 0xe]);
        let mut f = frame(&m);
        f.registers[0] = Word(1f32.to_bits());
        f.registers[1] = Word(0);
        f.run().unwrap();
        assert_eq!(f.wide(0).unwrap(), i64::MIN as u64);
        assert_eq!(f.word(2).unwrap(), i32::MIN as u32);
        let m = method(2, &[0x0080, 0x008c, 0x0088, 0xe]);
        let mut f = frame(&m);
        f.set_wide(0, f64::NAN.to_bits()).unwrap();
        f.run().unwrap();
        assert_eq!(f.wide(0).unwrap(), 0);
    }

    #[test]
    fn invalid_source_or_short_destination_leaves_registers_unchanged() {
        for (op, value) in [
            (0x82, Register::Reference(1)),
            (0x83, Word(1)),
            (0x8c, Word(1)),
            (0xc9, Register::Uninitialized),
        ] {
            let m = method(1, &[op, 0xe]);
            let mut f = frame(&m);
            f.registers[0] = value;
            assert!(f.run().is_err());
            assert_eq!(f.registers, [value]);
        }
    }
}
