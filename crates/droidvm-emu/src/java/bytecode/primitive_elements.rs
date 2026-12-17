//! DEX 23x primitive array operations. Android 16 ART uses typed array
//! elements for narrow loads and raw words for integer/floating-point pairs.
use super::{Frame, Register};
use crate::{java::arrays, Engine, Error};

impl Frame<'_> {
    pub(super) fn primitive_element(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let opcode = instruction as u8;
        let value = usize::from(instruction >> 8);
        let wide = matches!(opcode, 0x45 | 0x4c);
        if value + usize::from(wide) >= self.registers.len() {
            return Err(self.invalid("primitive array value register out of bounds"));
        }
        // Capture both inputs before a load can overwrite either register.
        let operands = self.unit(1)?;
        let id = match self.get(usize::from(operands & 255))? {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("array operand is not a reference")),
        };
        let Register::Word(index) = self.get(usize::from(operands >> 8))? else {
            return Err(self.invalid("array index is not a word"));
        };
        let index = index as i32;
        let store = match opcode {
            0x44 | 0x45 | 0x47..=0x4a => None,
            0x4c => Some(self.wide(value)?),
            0x4b | 0x4e..=0x51 => {
                let Register::Word(word) = self.get(value)? else {
                    return Err(self.invalid("primitive array store requires a word"));
                };
                Some(u64::from(word))
            }
            _ => return Err(self.unsupported(opcode)),
        };
        let (actual, bytes) = arrays::element(engine, id, index)?;
        // Verify the full component descriptor even for equal-width types.
        let (descriptor, width) = match (opcode, actual) {
            (0x44 | 0x4b, "[I") => ("[I", 4),
            (0x44 | 0x4b, "[F") => ("[F", 4),
            (0x45 | 0x4c, "[J") => ("[J", 8),
            (0x45 | 0x4c, "[D") => ("[D", 8),
            (0x47 | 0x4e, "[Z") => ("[Z", 1),
            (0x48 | 0x4f, "[B") => ("[B", 1),
            (0x49 | 0x50, "[C") => ("[C", 2),
            (0x4a | 0x51, "[S") => ("[S", 2),
            _ => return Err(self.invalid("array component differs from primitive opcode")),
        };
        if bytes.len() != width {
            return Err(self.invalid("primitive array element width mismatch"));
        }
        if let Some(bits) = store {
            return arrays::put_element(
                engine,
                id,
                index,
                descriptor,
                &bits.to_le_bytes()[..width],
            );
        }

        let mut raw = [0; 8];
        raw[..width].copy_from_slice(bytes);
        let bits = u64::from_le_bytes(raw);
        // ART BooleanArray is PrimitiveArray<uint8_t>. Preserve noncanonical
        // bytes, including those installed by fill-array-data.
        let word = match opcode {
            0x45 => return self.set_wide(value, bits),
            0x48 => i32::from(bits as i8) as u32,
            0x4a => i32::from(bits as i16) as u32,
            _ => bits as u32,
        };
        self.set(value, Register::Word(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::MethodRef;
    use droidvm_apk::dex::{Code, Method};

    fn run(engine: &mut Engine, units: &[u16], registers: &mut [Register]) -> Result<(), Error> {
        let method = Method {
            name: "elements".into(),
            descriptor: "()V".into(),
            access_flags: 9,
            code: Some(Code {
                registers: registers.len() as u16,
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
            registers: registers.to_vec(),
            pc: 0,
            pending_result: None,
            constructor: None,
        };
        let result = frame.run_with_engine(Some(engine));
        registers.copy_from_slice(&frame.registers);
        result.map(|_| ())
    }

    #[test]
    fn narrow_stores_truncate_and_loads_extend_by_descriptor() {
        let mut engine = Engine::new().unwrap();
        for (descriptor, put, get, input, expected, width) in [
            ("[Z", 0x4e, 0x47, 0x1234_80ff, 255, 1),
            ("[B", 0x4f, 0x48, 0x1234_8080, 0xffff_ff80, 1),
            ("[C", 0x50, 0x49, 0x1234_d800, 0xd800, 2),
            ("[S", 0x51, 0x4a, 0x1234_8001, 0xffff_8001, 2),
            ("[I", 0x4b, 0x44, 0x8000_0000, 0x8000_0000, 4),
            ("[F", 0x4b, 0x44, 0x7fa1_2345, 0x7fa1_2345, 4),
        ] {
            let id = arrays::allocate(&mut engine, "Example", descriptor, 3).unwrap();
            let mut regs = [
                Register::Word(input),
                Register::Reference(id),
                Register::Word(1),
            ];
            // Load into the index register.
            run(
                &mut engine,
                &[put, 0x0201, 0x0200 | get, 0x0201, 0x0e],
                &mut regs,
            )
            .unwrap();
            assert_eq!(regs[2], Register::Word(expected), "{descriptor}");
            let bytes = arrays::primitive_bytes(&engine, id).unwrap();
            assert_eq!(&bytes[width..width * 2], &input.to_le_bytes()[..width]);
            assert_eq!(&bytes[..width], &bytes[width * 2..]);
            assert!(bytes[..width].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn wide_nan_and_integer_bits_survive_overlapping_both_inputs() {
        let mut engine = Engine::new().unwrap();
        for descriptor in ["[J", "[D"] {
            let id = arrays::allocate(&mut engine, "Example", descriptor, 1).unwrap();
            let mut regs = [
                Register::Word(0x89ab_cdef),
                Register::Word(0xfff0_0123),
                Register::Reference(id),
                Register::Word(0),
            ];
            run(
                &mut engine,
                &[0x004c, 0x0302, 0x0245, 0x0302, 0x0e],
                &mut regs,
            )
            .unwrap();
            assert_eq!(regs[..2], regs[2..]);
            assert_eq!(
                arrays::primitive_bytes(&engine, id).unwrap(),
                &0xfff0_0123_89ab_cdef_u64.to_le_bytes()
            );
        }
    }

    #[test]
    fn all_three_23x_operands_use_eight_bits_and_wide_high_word_does_not_wrap() {
        let mut engine = Engine::new().unwrap();
        let id = arrays::allocate(&mut engine, "Example", "[J", 1).unwrap();
        let mut regs = [Register::Uninitialized; 257];
        regs[251] = Register::Word(0x89ab_cdef);
        regs[252] = Register::Word(0x0123_4567);
        regs[253] = Register::Reference(id);
        regs[254] = Register::Word(0);
        run(
            &mut engine,
            &[0xfb4c, 0xfefd, 0xff45, 0xfefd, 0x0e],
            &mut regs,
        )
        .unwrap();
        assert_eq!(regs[255..], regs[251..253]);
        assert_eq!(regs[0], Register::Uninitialized);
    }

    #[test]
    fn reference_array_does_not_alias_a_wide_primitive_array() {
        let mut engine = Engine::new().unwrap();
        let id = arrays::allocate(&mut engine, "Example", "[[J", 1).unwrap();
        let initial = [
            Register::Word(1),
            Register::Word(2),
            Register::Reference(id),
            Register::Word(0),
        ];
        for opcode in [0x45, 0x4c] {
            let mut regs = initial;
            assert!(run(&mut engine, &[opcode, 0x0302, 0x0e], &mut regs).is_err());
            assert_eq!(regs, initial);
            assert_eq!(arrays::get_reference(&engine, id, 0).unwrap(), 0);
        }
    }

    #[test]
    fn mismatched_component_or_invalid_wide_pair_never_mutates_storage_or_registers() {
        let mut engine = Engine::new().unwrap();
        for (descriptor, opcode) in [
            ("[B", 0x47),
            ("[Z", 0x4f),
            ("[C", 0x4a),
            ("[S", 0x50),
            ("[I", 0x45),
            ("[J", 0x4b),
            ("[D", 0x44),
            ("[F", 0x4c),
            ("[J", 0x0345),
            ("[D", 0x034c),
        ] {
            let id = arrays::allocate(&mut engine, "Example", descriptor, 1).unwrap();
            let initial = [
                Register::Word(0xdead_beef),
                Register::Word(0x89ab_cdef),
                Register::Reference(id),
                Register::Word(0),
            ];
            let mut regs = initial;
            assert!(run(&mut engine, &[opcode, 0x0302, 0x0e], &mut regs).is_err());
            assert_eq!(initial, regs);
            assert!(arrays::primitive_bytes(&engine, id)
                .unwrap()
                .iter()
                .all(|&b| b == 0));
        }
    }

    #[test]
    fn null_precedes_negative_index_and_failed_wide_store_preserves_bytes() {
        let mut engine = Engine::new().unwrap();
        let id = arrays::allocate(&mut engine, "Example", "[J", 1).unwrap();
        for (reference, index, expected) in [
            (Register::Word(0), u32::MAX, "NullPointerException"),
            (Register::Reference(0), 1, "NullPointerException"),
            (
                Register::Reference(id),
                u32::MAX,
                "ArrayIndexOutOfBoundsException",
            ),
            (Register::Reference(id), 1, "ArrayIndexOutOfBoundsException"),
        ] {
            for opcode in [0x45, 0x4c] {
                let initial = [
                    Register::Word(1),
                    Register::Word(2),
                    reference,
                    Register::Word(index),
                ];
                let mut regs = initial;
                let error = run(&mut engine, &[opcode, 0x0302, 0x0e], &mut regs).unwrap_err();
                assert!(
                    matches!(error, Error::InvalidJavaArray(message) if message.contains(expected))
                );
                assert_eq!(initial, regs);
            }
        }
        for high in [Register::Reference(id), Register::Uninitialized] {
            let mut regs = [
                Register::Word(1),
                high,
                Register::Reference(id),
                Register::Word(0),
            ];
            assert!(run(&mut engine, &[0x4c, 0x0302, 0x0e], &mut regs).is_err());
        }
        assert_eq!(arrays::primitive_bytes(&engine, id).unwrap(), &[0; 8]);
    }
}
