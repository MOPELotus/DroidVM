//! Android 16 ART `MethodVerifierImpl::CheckAndMarkSwitchTargets` and
//! `interpreter_common.h` (`DoPackedSwitch`, `DoSparseSwitch`).
use super::{Invalid, Layout};

enum Keys<'a> {
    Packed(i32),
    Sparse(&'a [u16]),
}

struct Table<'a> {
    keys: Keys<'a>,
    targets: &'a [u16],
}

fn signed(units: &[u16], index: usize) -> i32 {
    (u32::from(units[index]) | (u32::from(units[index + 1]) << 16)) as i32
}

impl Table<'_> {
    // Lookup is independent of verification: no case scan on a guest loop.
    fn offset(&self, value: i32) -> i32 {
        let count = self.targets.len() / 2;
        let index = match self.keys {
            Keys::Packed(first) => {
                // Subtraction of two valid signed keys can overflow i32.
                let difference = i64::from(value) - i64::from(first);
                if difference < 0 || difference >= count as i64 {
                    return 3;
                }
                difference as usize
            }
            Keys::Sparse(keys) => {
                let (mut lo, mut hi) = (0, count);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if signed(keys, 2 * mid) < value {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                if lo == count || signed(keys, 2 * lo) != value {
                    return 3;
                }
                lo
            }
        };
        signed(self.targets, 2 * index)
    }
}

impl Layout {
    fn switch_table<'a>(&self, units: &'a [u16], pc: usize) -> Result<Table<'a>, Invalid> {
        let packed = units[pc] as u8 == 0x2b;
        let signature = if packed { 0x0100 } else { 0x0200 };
        // The first layout pass validated alignment and the full extent of
        // every payload. An identical signature inside its body is not a start.
        let start = pc
            .checked_add_signed(signed(units, pc + 1) as isize)
            .filter(|&p| self.starts.get(p) == Some(&2) && units[p] == signature)
            .ok_or((pc, "switch target is not a matching payload"))?;
        let words = 2 * usize::from(units[start + 1]);
        let data = &units[start + 2..];
        let (keys, rest) = if packed {
            (Keys::Packed(signed(data, 0)), &data[2..])
        } else {
            (Keys::Sparse(&data[..words]), &data[words..])
        };
        Ok(Table {
            keys,
            targets: &rest[..words],
        })
    }

    pub(super) fn validate_switch(
        &self,
        units: &[u16],
        pc: usize,
        budget: &mut usize,
    ) -> Result<(), Invalid> {
        let table = self.switch_table(units, pc)?;
        let count = table.targets.len() / 2;
        *budget = budget
            .checked_sub(count)
            .ok_or((pc, "switch validation budget exceeded"))?;
        match table.keys {
            Keys::Packed(first) => {
                if count > 1 && first.checked_add(count as i32 - 1).is_none() {
                    return Err((pc, "packed-switch key range overflows int32"));
                }
            }
            Keys::Sparse(keys) => {
                for i in 1..count {
                    if signed(keys, 2 * (i - 1)) >= signed(keys, 2 * i) {
                        return Err((pc, "sparse-switch keys are not strictly increasing"));
                    }
                }
            }
        }
        // Both the payload and each case displacement are relative to the
        // switch instruction, including when several switches share a table.
        self.branch_target(units, pc, 3)?;
        for offset in table.targets.chunks_exact(2) {
            self.branch_target(units, pc, signed(offset, 0))?;
        }
        Ok(())
    }

    pub(super) fn switch_target(
        &self,
        units: &[u16],
        pc: usize,
        key: i32,
    ) -> Result<usize, Invalid> {
        let offset = self.switch_table(units, pc)?.offset(key);
        self.branch_target(units, pc, offset)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tests::run, Layout, Register};
    use crate::{java::bytecode::returns::Returned, Error};
    use Register::{Reference, Uninitialized, Word};

    fn method(opcode: u16, payload: &[u16]) -> Vec<u16> {
        let mut units = vec![
            0,
            0x0100 | opcode,
            11,
            0, // switch v1 at pc 1, payload at pc 12
            0x1212,
            0x020f, // fallthrough returns 1
            0x2212,
            0x020f, // +5 returns 2
            0x3212,
            0x020f, // +7 returns 3
            0x4212,
            0x020f, // +9 returns 4
        ];
        units.extend_from_slice(payload);
        units
    }

    fn check(units: &[u16], cases: &[(i32, u32)]) {
        for &(key, expected) in cases {
            assert_eq!(
                run(units, Uninitialized, Word(key as u32)).unwrap(),
                Returned::Word(expected),
                "key {key}"
            );
        }
    }

    #[test]
    fn packed_index_is_signed_and_does_not_overflow_when_missing() {
        let units = method(0x2b, &[0x0100, 3, 0xfffe, 0xffff, 5, 0, 7, 0, 9, 0]);
        check(
            &units,
            &[
                (i32::MIN, 1),
                (-3, 1),
                (-2, 2),
                (-1, 3),
                (0, 4),
                (1, 1),
                (i32::MAX, 1),
            ],
        );
        let units = method(0x2b, &[0x0100, 1, 0xffff, 0x7fff, 5, 0]);
        check(&units, &[(i32::MIN, 1), (i32::MAX, 2)]);
    }

    #[test]
    fn sparse_search_preserves_signed_key_order_and_holes() {
        let units = method(
            0x2c,
            &[
                0x0200, 3, 0, 0x8000, 0xffff, 0xffff, 0xffff, 0x7fff, 9, 0, 7, 0, 5, 0,
            ],
        );
        check(
            &units,
            &[(i32::MIN, 4), (-2, 1), (-1, 3), (0, 1), (i32::MAX, 2)],
        );
    }

    #[test]
    fn empty_tables_fall_through_but_still_require_a_valid_word_register() {
        for mut units in [method(0x2b, &[0x0100, 0, 0, 0]), method(0x2c, &[0x0200, 0])] {
            check(&units, &[(i32::MIN, 1), (0, 1), (i32::MAX, 1)]);
            for bad in [Uninitialized, Reference(0), Reference(1)] {
                assert!(matches!(
                    run(&units, Word(2), bad),
                    Err(Error::InvalidJavaBytecode { .. })
                ));
            }
            units[1] |= 0xfe00;
            assert!(run(&units, Word(2), Word(0)).is_err());
        }
    }

    #[test]
    fn backward_payload_and_backward_case_are_relative_to_switch_pc() {
        for (opcode, marker) in [(0x2b, 0x0100), (0x2c, 0x0200)] {
            let units = [
                0x0a28,
                0x010f, // skip return v1 and the data
                marker,
                1,
                0xfff9,
                0xffff,
                0xfff7,
                0xffff, // key -7, target -9
                0,
                0,
                0x0100 | opcode,
                0xfff8,
                0xffff, // payload at -8
                0x000f, // default returns v0
            ];
            for (key, expected) in [(-7_i32, (-7_i32) as u32), (0, 42)] {
                assert_eq!(
                    run(&units, Word(42), Word(key as u32)).unwrap(),
                    Returned::Word(expected)
                );
            }
        }
    }

    #[test]
    fn both_displacements_use_the_full_signed_32_bits() {
        // The table and the matching case both lie beyond a 16-bit PC.
        let mut units = vec![0x012b, 2, 1, 0x000f];
        units.resize(65_536, 0);
        units.extend_from_slice(&[0x010f, 0, 0x0100, 1, 7, 0, 0, 1]);
        assert_eq!(run(&units, Word(42), Word(7)).unwrap(), Returned::Word(7));
        assert_eq!(run(&units, Word(42), Word(6)).unwrap(), Returned::Word(42));
        for (lo, hi) in [(0, 0x8000), (0xffff, 0x7fff), (2, 0)] {
            units[1] = lo;
            units[2] = hi;
            assert!(Layout::decode(&units).is_err());
        }
    }

    #[test]
    fn malformed_keys_payloads_and_unselected_targets_are_rejected() {
        for units in [
            method(0x2b, &[0x0200, 0]), // wrong kind
            method(0x2c, &[0x0100, 0, 0, 0]),
            method(0x2b, &[0x0100, u16::MAX, 0, 0]), // truncated
            method(0x2c, &[0x0200, u16::MAX]),
            method(0x2b, &[0x0100, 2, 0xffff, 0x7fff, 5, 0, 7, 0]), // overflow
            method(0x2c, &[0x0200, 2, 1, 0, 1, 0, 5, 0, 7, 0]),     // duplicate
            method(0x2c, &[0x0200, 2, 1, 0, 0xffff, 0xffff, 5, 0, 7, 0]),
            vec![0x002b, 5, 0, 0x0e, 0, 0x0100, 0, 0, 0], // odd pc
            vec![0x002b, 8, 0, 0x0e, 0x0300, 2, 4, 0, 0x0100, 0, 0, 0], // embedded marker
            vec![0, 0x002c, 3, 0, 0x0200, 0],             // fallthrough into data
        ] {
            assert!(Layout::decode(&units).is_err(), "{units:x?}");
        }
        for (lo, hi) in [(1, 0), (11, 0), (19, 0), (0, 0x8000), (0xffff, 0x7fff)] {
            let units = method(0x2b, &[0x0100, 2, 0, 0, 5, 0, lo, hi]);
            assert!(Layout::decode(&units).is_err());
        }
        for opcode in 0x0a..=0x0d {
            let mut units = method(0x2c, &[0x0200, 1, 1, 0, 5, 0]);
            units[6] = opcode;
            assert!(Layout::decode(&units).is_err());
        }
    }

    #[test]
    fn shared_payload_is_checked_from_each_origin_with_bounded_total_work() {
        let mut shared = [0x2b, 8, 0, 0x2b, 5, 0, 0x0e, 0, 0x0100, 1, 0, 0, 3, 0];
        Layout::decode(&shared).unwrap();
        shared[12] = 6; // first switch targets pc 6, second targets payload interior
        assert!(matches!(Layout::decode(&shared), Err((3, _))));

        let mut units = Vec::new();
        for pc in (0_u16..96).step_by(3) {
            units.extend_from_slice(&[0x2b, 98 - pc, 0]);
        }
        units.extend_from_slice(&[0x0e, 0, 0x0100, 128, 0, 0]);
        units.extend_from_slice(&[0; 256]); // each target is a permitted self loop
        assert!(matches!(Layout::decode(&units), Err((_, reason)) if reason.contains("budget")));
    }

    #[test]
    fn zero_displacement_is_a_real_loop_subject_to_instruction_budget() {
        let units = method(0x2b, &[0x0100, 1, 0, 0, 0, 0]);
        assert!(
            matches!(run(&units, Uninitialized, Word(0)), Err(Error::InvalidJavaBytecode { reason, .. }) if reason.contains("budget"))
        );
    }
}
