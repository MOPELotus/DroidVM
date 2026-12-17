//! Structural instruction boundaries and ordinary branch semantics, not a DEX verifier.
mod switch;
use super::{Frame, Register};
use crate::Error;
use serde::Deserialize;
use std::sync::OnceLock;
type Invalid = (usize, &'static str);
#[derive(Deserialize)]
struct Profile {
    schema: u32,
    widths: Vec<u8>,
}
fn widths() -> &'static [u8] {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    &PROFILE
        .get_or_init(|| {
            let p: Profile = serde_json::from_str(include_str!(
                "../../../../../profiles/android-36/dex-instructions.json"
            ))
            .expect("fixed DEX width profile");
            assert_eq!(p.schema, 1);
            assert_eq!(p.widths.len(), 256);
            p
        })
        .widths
}
pub(super) struct ArrayPayload<'a> {
    pub width: usize,
    pub count: usize,
    pub data: &'a [u16],
}

pub(super) struct Layout {
    starts: Vec<u8>,
}
impl Layout {
    pub(super) fn decode(units: &[u16]) -> Result<Self, Invalid> {
        let mut layout = Self {
            starts: vec![0; units.len()],
        };
        let mut pc = 0;
        while pc < units.len() {
            let unit = units[pc];
            let payload = unit as u8 == 0 && unit != 0;
            let width = if payload {
                payload_width(units, pc)?
            } else {
                usize::from(widths()[usize::from(unit as u8)])
            };
            if width == 0 {
                return Err((pc, "unused opcode in method layout"));
            }
            let end = pc
                .checked_add(width)
                .filter(|end| *end <= units.len())
                .ok_or((pc, "truncated instruction or payload"))?;
            layout.starts[pc] = if payload { 2 } else { 1 };
            pc = end;
        }
        // A switch payload may be shared but its destinations are relative
        // to each use. Bound validation work linearly in method size.
        let mut switch_budget = units.len().saturating_mul(8);
        for (pc, &kind) in layout.starts.iter().enumerate() {
            if kind == 1 {
                match units[pc] as u8 {
                    0x26 => {
                        layout.array_payload(units, pc)?;
                    }
                    0x2b | 0x2c => layout.validate_switch(units, pc, &mut switch_budget)?,
                    0x28..=0x2a | 0x32..=0x3d => {
                        layout.target(units, pc)?;
                    }
                    _ => {}
                }
            }
        }
        Ok(layout)
    }
    pub(super) fn is_boundary(&self, pc: usize) -> bool {
        pc == self.starts.len() || self.starts.get(pc).is_some_and(|kind| *kind != 0)
    }
    pub(super) fn is_instruction(&self, pc: usize) -> bool {
        self.starts.get(pc) == Some(&1)
    }
    // Format 31t: the signed displacement is in 16-bit code units and
    // relative to this instruction. Only a whole payload boundary is legal.
    pub(super) fn array_payload<'a>(
        &self,
        units: &'a [u16],
        pc: usize,
    ) -> Result<ArrayPayload<'a>, Invalid> {
        let offset = (u32::from(units[pc + 1]) | u32::from(units[pc + 2]) << 16) as i32;
        let start = pc
            .checked_add_signed(offset as isize)
            .filter(|&p| self.starts.get(p) == Some(&2) && units[p] == 0x0300)
            .ok_or((pc, "fill-array-data target is not an array payload"))?;
        // decode has checked the full extent of every payload (including
        // padding) before it verifies references, even for backward targets.
        let len = payload_width(units, start)?;
        let count = u32::from(units[start + 2]) | u32::from(units[start + 3]) << 16;
        Ok(ArrayPayload {
            width: usize::from(units[start + 1]),
            count: count as usize,
            data: &units[start + 4..start + len],
        })
    }
    fn target(&self, units: &[u16], pc: usize) -> Result<usize, Invalid> {
        let opcode = units[pc] as u8;
        if matches!(opcode, 0x29 | 0x2a) && units[pc] >> 8 != 0 {
            return Err((pc, "reserved goto bits"));
        }
        let offset = match opcode {
            0x28 => i32::from((units[pc] >> 8) as u8 as i8),
            0x2a => (u32::from(units[pc + 1]) | u32::from(units[pc + 2]) << 16) as i32,
            _ => i32::from(units[pc + 1] as i16),
        };
        if offset == 0 && opcode != 0x2a {
            return Err((pc, "zero conditional/short goto offset"));
        }
        self.branch_target(units, pc, offset)
    }
    fn branch_target(&self, units: &[u16], pc: usize, offset: i32) -> Result<usize, Invalid> {
        let target = pc
            .checked_add_signed(offset as isize)
            .filter(|target| self.is_instruction(*target))
            .ok_or((pc, "branch target is not an instruction boundary"))?;
        if matches!(units[target] as u8, 0x0a..=0x0d) {
            return Err((pc, "branch into move-result/exception"));
        }
        Ok(target)
    }
}
fn payload_width(units: &[u16], pc: usize) -> Result<usize, Invalid> {
    let invalid = (pc, "invalid or truncated data payload");
    if pc % 2 != 0 {
        return Err((pc, "unaligned data payload"));
    }
    let size = usize::from(*units.get(pc + 1).ok_or(invalid)?);
    match units[pc] {
        0x0100 => size
            .checked_mul(2)
            .and_then(|n| n.checked_add(4))
            .ok_or(invalid),
        0x0200 => size
            .checked_mul(4)
            .and_then(|n| n.checked_add(2))
            .ok_or(invalid),
        0x0300 => {
            if !matches!(size, 1 | 2 | 4 | 8) {
                return Err(invalid);
            }
            let count = u32::from(*units.get(pc + 2).ok_or(invalid)?)
                | u32::from(*units.get(pc + 3).ok_or(invalid)?) << 16;
            usize::try_from(count)
                .ok()
                .and_then(|n| n.checked_mul(size))
                .and_then(|n| n.checked_add(1))
                .map(|n| n / 2)
                .and_then(|n| n.checked_add(4))
                .ok_or(invalid)
        }
        _ => Err(invalid),
    }
}
impl Frame<'_> {
    pub(super) fn branch(&self, instruction: u16, layout: &Layout) -> Result<usize, Error> {
        let opcode = instruction as u8;
        if matches!(opcode, 0x2b | 0x2c) {
            let Register::Word(key) = self.get(usize::from(instruction >> 8))? else {
                return Err(self.invalid("switch key requires an integer word"));
            };
            return layout
                .switch_target(&self.code().units, self.pc, key as i32)
                .map_err(|(pc, reason)| self.invalid_at(pc, reason));
        }
        let target = layout
            .target(&self.code().units, self.pc)
            .map_err(|(pc, reason)| self.invalid_at(pc, reason))?;
        if matches!(opcode, 0x28..=0x2a) {
            return Ok(target);
        }
        let packed = usize::from(instruction >> 8);
        let (left, right) = if opcode < 0x38 {
            (self.get(packed & 15)?, self.get(packed >> 4)?)
        } else {
            (self.get(packed)?, Register::Word(0))
        };
        let kind = (opcode - 0x32) % 6;
        let taken = if kind <= 1 {
            let equal = match (left, right) {
                (Register::Word(a), Register::Word(b)) => a == b,
                (Register::Reference(a), Register::Reference(b)) => a == b,
                (Register::Reference(a), Register::Word(0))
                | (Register::Word(0), Register::Reference(a)) => a == 0,
                _ => return Err(self.invalid("incompatible equality operands")),
            };
            equal == (kind == 0)
        } else {
            let (Register::Word(a), Register::Word(b)) = (left, right) else {
                return Err(self.invalid("ordered branch requires integer words"));
            };
            let (a, b) = (a as i32, b as i32);
            match kind {
                2 => a < b,
                3 => a >= b,
                4 => a > b,
                _ => a <= b,
            }
        };
        Ok(if taken { target } else { self.pc + 2 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::returns::Returned;
    use droidvm_apk::dex::{Code, Method};
    pub(super) fn run(units: &[u16], left: Register, right: Register) -> Result<Returned, Error> {
        let method = Method {
            name: "branch".into(),
            descriptor: "()I".into(),
            access_flags: 9,
            code: Some(Code {
                registers: 3,
                incoming: 0,
                outgoing: 0,
                tries: 0,
                exceptions: None,
                units: units.into(),
            }),
        };
        Frame {
            class: "Example".into(),
            method: super::super::MethodRef::Borrowed(&method),
            source: None,
            registers: vec![left, right, Register::Uninitialized],
            pc: 0,
            pending_result: None,
            constructor: None,
        }
        .run_with_engine(None)
    }
    fn evaluate(opcode: u16, left: Register, right: Register) -> Result<bool, Error> {
        let instruction = if opcode < 0x38 {
            opcode | 0x1000
        } else {
            opcode
        };
        let result = run(
            &[instruction, 4, 0x1212, 0x020f, 0x2212, 0x020f],
            left,
            right,
        )?;
        Ok(result == Returned::Word(2))
    }
    #[test]
    fn all_twelve_conditions_take_and_fall_through_with_signed_integer_semantics() {
        for (left, right) in [
            (i32::MIN, i32::MAX),
            (-1, 0),
            (0, 0),
            (1, 0),
            (i32::MAX, i32::MIN),
        ] {
            let expected = [
                left == right,
                left != right,
                left < right,
                left >= right,
                left > right,
                left <= right,
            ];
            for (kind, expected) in expected.into_iter().enumerate() {
                assert_eq!(
                    evaluate(
                        0x32 + kind as u16,
                        Register::Word(left as u32),
                        Register::Word(right as u32)
                    )
                    .unwrap(),
                    expected
                );
            }
        }
        for left in [i32::MIN, -1, 0, 1, i32::MAX] {
            let expected = [
                left == 0,
                left != 0,
                left < 0,
                left >= 0,
                left > 0,
                left <= 0,
            ];
            for (kind, expected) in expected.into_iter().enumerate() {
                assert_eq!(
                    evaluate(
                        0x38 + kind as u16,
                        Register::Word(left as u32),
                        Register::Uninitialized
                    )
                    .unwrap(),
                    expected
                );
            }
        }
    }
    #[test]
    fn reference_equality_preserves_identity_and_null_without_ordering_handles() {
        for (left, right, equal) in [
            (Register::Reference(99), Register::Reference(99), true),
            (Register::Reference(99), Register::Reference(100), false),
            (Register::Reference(0), Register::Word(0), true),
            (Register::Word(0), Register::Reference(99), false),
        ] {
            assert_eq!(evaluate(0x32, left, right).unwrap(), equal);
            assert_eq!(evaluate(0x33, left, right).unwrap(), !equal);
            for opcode in 0x34..=0x37 {
                assert!(evaluate(opcode, left, right).is_err());
            }
        }
        assert!(evaluate(0x38, Register::Reference(0), Register::Uninitialized).unwrap());
        assert!(evaluate(0x39, Register::Reference(42), Register::Uninitialized).unwrap());
        assert!(evaluate(0x32, Register::Reference(42), Register::Word(42)).is_err());
        for opcode in 0x3a..=0x3d {
            assert!(evaluate(opcode, Register::Reference(42), Register::Word(0)).is_err());
        }
        assert!(evaluate(0x38, Register::Uninitialized, Register::Word(0)).is_err());
    }
    #[test]
    fn goto_forms_use_signed_relative_offsets_and_budget_real_backward_loops() {
        let blank = Register::Uninitialized;
        for units in [
            vec![0x0228, 0, 0x2212, 0x020f],
            vec![0x0029, 3, 0, 0x2212, 0x020f],
            vec![0x002a, 4, 0, 0, 0x2212, 0x020f],
            vec![0x0328, 0x010f, 0, 0xfe28],
            vec![0x0428, 0x010f, 0, 0, 0x0029, 0xfffd],
            vec![0x0428, 0x010f, 0, 0, 0x002a, 0xfffd, 0xffff],
        ] {
            assert_eq!(
                run(&units, blank, Register::Word(2)).unwrap(),
                Returned::Word(2),
                "{units:?}"
            );
        }
        assert!(
            matches!(run(&[0x002a,0,0],blank,blank),Err(Error::InvalidJavaBytecode{reason,..}) if reason.contains("budget"))
        );
    }
    #[test]
    fn invalid_targets_reserved_bits_and_bad_layouts_are_rejected_even_when_not_taken() {
        for units in [
            vec![0x0028],
            vec![0x0029, 0],
            vec![0xff28],
            vec![0x0428, 0x0e],
            vec![0x0228, 0x0013, 0x000e, 0x0e],
            vec![0x0139, 1, 0x0e],
            vec![0x0129, 2, 0x0e],
            vec![0x012a, 3, 0, 0x0e],
            vec![0x0228, 0, 0x000a, 0x020f],
            vec![0x002a, 1],
            vec![0x0038, 0, 0x0e],
            vec![0x0038, 1, 0x0e],
            vec![0x0e, 0x73],
            vec![0x0e, 0x0014, 0],
        ] {
            assert!(
                matches!(
                    run(&units, Register::Word(0), Register::Word(0)),
                    Err(Error::InvalidJavaBytecode { .. })
                ),
                "{units:?}"
            );
        }
    }
    #[test]
    fn payloads_are_sized_but_never_branch_or_fallthrough_targets() {
        for payload in [
            vec![0x0100, 1, 0, 0, 0, 0],
            vec![0x0200, 1, 0, 0, 0, 0],
            vec![0x0300, 1, 1, 0, 0xabcd],
        ] {
            let mut units = vec![0x1212, 0x020f];
            units.extend(payload);
            assert_eq!(
                run(&units, Register::Uninitialized, Register::Uninitialized).unwrap(),
                Returned::Word(1)
            );
            units[0] = 0x0228;
            assert!(Layout::decode(&units).is_err());
            units[0] = 0;
            units[1] = 0;
            assert!(run(&units, Register::Uninitialized, Register::Uninitialized).is_err());
        }
        for payload in [
            vec![0x0100],
            vec![0x0100, 1, 0, 0],
            vec![0x0200, 2],
            vec![0x0300, 3, 0, 0],
            vec![0x0300, 8, 0xffff, 0xffff],
            vec![0x0400, 0],
        ] {
            assert!(Layout::decode(&payload).is_err());
        }
        assert!(Layout::decode(&[0, 0x0100, 0, 0, 0]).is_err()); // aligned to 4 bytes, not 2
    }
}
