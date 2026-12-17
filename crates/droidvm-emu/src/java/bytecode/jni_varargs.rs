//! Android `AArch64` LP64, little endian. AAPCS64 2025Q1, "Definition of
//! `va_list`" and "Variable Argument Lists": separate GP/FP saves and one stack.
//! <https://github.com/ARM-software/abi-aa/blob/2025Q1/aapcs64/aapcs64.rst>
//! ART `android-16.0.0_r1` `runtime/reflection.cc`, `ArgArray::BuildArgArrayFromVarArgs`.
//! <https://android.googlesource.com/platform/art/+/android-16.0.0_r1/runtime/reflection.cc#104>
use super::Register;
use crate::{java::Type, Engine, Error};

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(format!("JNI va_list: {reason}"))
}

struct SaveArea {
    top: u64,
    offset: i32,
    stride: i32,
}

impl SaveArea {
    fn next(&mut self, stack: &mut u64) -> Result<u64, Error> {
        // Only the area actually consumed needs a valid pointer. AAPCS64
        // permits a stack-only layout with both save areas disabled.
        if self.offset >= 0 {
            let slot = *stack;
            if slot == 0 || slot % 8 != 0 {
                return Err(invalid("invalid stack argument pointer"));
            }
            *stack = slot
                .checked_add(8)
                .ok_or_else(|| invalid("stack overflow"))?;
            return Ok(slot);
        }
        // At most x0..x7 or v0..v7. Every JNI argument uses one slot.
        if self.offset < -8 * self.stride || self.offset % self.stride != 0 || self.top % 16 != 0 {
            return Err(invalid("invalid register save area"));
        }
        let slot = self
            .top
            .checked_add_signed(i64::from(self.offset))
            .filter(|&address| address != 0)
            .ok_or_else(|| invalid("save area pointer underflow"))?;
        self.offset += self.stride;
        Ok(slot)
    }
}

pub(super) fn decode(
    engine: &Engine,
    list: u64,
    parameters: &[Type],
) -> Result<Vec<Register>, Error> {
    if parameters.is_empty() {
        return Ok(Vec::new());
    }
    if list == 0 || list % 8 != 0 {
        return Err(invalid("invalid list pointer"));
    }
    // The guest owns the va_list. Advance only these local cursors.
    let layout = engine.read(list, 32)?;
    let mut stack = u64::from_le_bytes(layout[..8].try_into().unwrap());
    let mut general = SaveArea {
        top: u64::from_le_bytes(layout[8..16].try_into().unwrap()),
        offset: i32::from_le_bytes(layout[24..28].try_into().unwrap()),
        stride: 8,
    };
    let mut floating = SaveArea {
        top: u64::from_le_bytes(layout[16..24].try_into().unwrap()),
        offset: i32::from_le_bytes(layout[28..].try_into().unwrap()),
        stride: 16,
    };
    let mut args = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        let argument = match parameter {
            // The C promotions and ART use jint for all five shorties.
            Type::Primitive(b'Z' | b'B' | b'C' | b'S' | b'I') => {
                let bytes = engine.read(general.next(&mut stack)?, 4)?;
                Register::Word(u32::from_le_bytes(bytes.try_into().unwrap()))
            }
            Type::Primitive(b'F') => {
                let bits = engine.read_u64(floating.next(&mut stack)?)?;
                Register::Word((f64::from_bits(bits) as f32).to_bits())
            }
            Type::Primitive(kind @ (b'D' | b'J')) => {
                let area = if *kind == b'D' {
                    &mut floating
                } else {
                    &mut general
                };
                let bits = engine.read_u64(area.next(&mut stack)?)?;
                args.push(Register::Word(bits as u32));
                Register::Word((bits >> 32) as u32)
            }
            Type::Object(_) | Type::Array(_, _) => Register::Reference(
                crate::jni::resolve_reference(engine, engine.read_u64(general.next(&mut stack)?)?)?,
            ),
            Type::Primitive(_) => return Err(invalid("unsupported parameter type")),
        };
        args.push(argument);
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, Descriptor};
    use Register::{Reference, Word};

    fn layout(engine: &mut Engine, stack: u64, gp: (u64, i32), fp: (u64, i32)) -> u64 {
        let list = engine.alloc_data(32, 8).unwrap();
        engine.write_u64(list, stack).unwrap();
        engine.write_u64(list + 8, gp.0).unwrap();
        engine.write_u64(list + 16, fp.0).unwrap();
        engine.write_u32(list + 24, gp.1 as u32).unwrap();
        engine.write_u32(list + 28, fp.1 as u32).unwrap();
        list
    }

    fn read(engine: &Engine, list: u64, descriptor: &str) -> Result<Vec<Register>, Error> {
        decode(engine, list, &Descriptor::parse(descriptor)?.parameters)
    }

    #[test]
    fn independent_save_areas_spill_to_shared_stack_without_advancing_guest_list() {
        let mut e = Engine::new().unwrap();
        let gp = e.alloc_data(16, 16).unwrap();
        let fp = e.alloc_data(32, 16).unwrap();
        let stack = e.alloc_data(32, 8).unwrap();
        let list = layout(&mut e, stack, (gp + 16, -8), (fp + 32, -32));
        e.write_u64(gp + 8, 0xaabb_ccdd_1122_3344).unwrap();
        e.write_u64(fp, 1.125_f64.to_bits()).unwrap();
        e.write_u64(fp + 8, u64::MAX).unwrap(); // upper lane ignored
        e.write_u64(fp + 16, 0x7ff8_aabb_1122_3344).unwrap();
        e.write_u64(stack, 0x8899_aabb_ccdd_eeff).unwrap();
        e.write_u64(stack + 8, (-0.0_f64).to_bits()).unwrap();
        e.write_u64(stack + 16, 0xdead_beef_89ab_cdef).unwrap();
        e.write_u64(stack + 24, 0x0123_4567_89ab_cdef).unwrap();
        let before = e.read(list, 32).unwrap();
        for _ in 0..2 {
            assert_eq!(
                read(&e, list, "(IFJDFID)V").unwrap(),
                [
                    Word(0x1122_3344),
                    Word(1.125_f32.to_bits()),
                    Word(0xccdd_eeff),
                    Word(0x8899_aabb),
                    Word(0x1122_3344),
                    Word(0x7ff8_aabb),
                    Word(0x8000_0000),
                    Word(0x89ab_cdef),
                    Word(0x89ab_cdef),
                    Word(0x0123_4567),
                ]
            );
            assert_eq!(e.read(list, 32).unwrap(), before);
        }
    }

    #[test]
    fn eight_fp_slots_are_distinct_from_the_stack_and_general_area() {
        let mut e = Engine::new().unwrap();
        let fp = e.alloc_data(128, 16).unwrap();
        let stack = e.alloc_data(16, 8).unwrap();
        let list = layout(&mut e, stack, (0, 8), (fp + 128, -128));
        let mut expected = Vec::new();
        for i in 0..8_u32 {
            let bits = (f64::from(i) + 0.25).to_bits();
            e.write_u64(fp + u64::from(i) * 16, bits).unwrap();
            expected.push(Word(bits as u32));
            expected.push(Word((bits >> 32) as u32));
        }
        // Nonnegative GP offset means exhausted. FP exhaustion follows v7.
        e.write_u32(stack, 27).unwrap();
        e.write_u64(stack + 8, 4.75_f64.to_bits()).unwrap();
        expected.extend([Word(27), Word(4.75_f32.to_bits())]);
        assert_eq!(read(&e, list, "(DDDDDDDDIF)V").unwrap(), expected);
    }

    #[test]
    fn all_promoted_integer_types_keep_the_complete_jint() {
        let mut e = Engine::new().unwrap();
        let stack = e.alloc_data(40, 8).unwrap();
        let list = layout(&mut e, stack, (0, 0), (0, 0));
        let values = [
            0xabcd_0002_u32,
            0x1234_0080,
            0x1234_d800,
            0xffff_8001,
            u32::MAX,
        ];
        for (i, value) in values.iter().enumerate() {
            e.write_u64(
                stack + i as u64 * 8,
                0xdead_beef_0000_0000 | u64::from(*value),
            )
            .unwrap();
        }
        assert_eq!(read(&e, list, "(ZBCSI)V").unwrap(), values.map(Word));
    }

    #[test]
    fn stack_float_does_not_consume_general_slots_and_references_keep_identity() {
        let mut e = Engine::new().unwrap();
        let string = e.new_string("example").unwrap();
        let array = arrays::allocate(&mut e, "Example", "[I", 1).unwrap();
        let gp = e.alloc_data(64, 16).unwrap();
        let stack = e.alloc_data(8, 8).unwrap();
        let list = layout(&mut e, stack, (gp + 64, -64), (0, 0));
        e.write_u64(stack, 2.5_f64.to_bits()).unwrap();
        e.write_u64(gp, string).unwrap();
        e.write_u64(gp + 8, array).unwrap();
        e.write_u64(gp + 16, 0).unwrap();
        assert_eq!(
            read(&e, list, "(FLjava/lang/String;[I[B)V").unwrap(),
            [
                Word(2.5_f32.to_bits()),
                Reference(string),
                Reference(array),
                Reference(0),
            ]
        );
        for unknown in [gp, string | (1 << 63)] {
            e.write_u64(gp, unknown).unwrap();
            assert!(matches!(
                read(&e, list, "(Ljava/lang/Object;)V"),
                Err(Error::InvalidJavaObject(_))
            ));
        }
    }

    #[test]
    fn bad_pointers_offsets_and_overflows_are_errors_only_when_used() {
        let mut e = Engine::new().unwrap();
        assert_eq!(read(&e, 0, "()V").unwrap(), Vec::new());
        for list in [0, 1, u64::MAX - 7, 0x7777_0000] {
            assert!(read(&e, list, "(I)V").is_err());
        }
        let memory = e.alloc_data(256, 16).unwrap();
        for stack in [0, 1, memory + 4, u64::MAX - 7, 0x7777_0000] {
            let list = layout(&mut e, stack, (0, 0), (0, 0));
            assert!(read(&e, list, "(D)V").is_err());
        }
        for (area, sig) in [
            ((memory + 128, -72), "(I)V"),
            ((memory + 128, -4), "(J)V"),
            ((memory + 128, -144), "(D)V"),
            ((memory + 128, -8), "(F)V"),
            ((memory + 1, -16), "(I)V"),
            ((0, -16), "(D)V"),
            ((16, -64), "(J)V"),
            ((0x7777_0000, -16), "(F)V"),
        ] {
            let list = layout(&mut e, memory, area, area);
            assert!(read(&e, list, sig).is_err(), "{area:?} {sig}");
        }
    }

    #[test]
    fn va_list_and_argument_reads_obey_guest_permissions() {
        use unicorn_engine::{uc_error, unicorn_const::Prot};
        let mut e = Engine::new().unwrap();
        let blocked = 0x7900_0000;
        e.uc.mem_map(blocked, crate::PAGE, Prot::WRITE).unwrap();
        let stack = layout(&mut e, blocked, (0, 0), (0, 0));
        let gp = layout(&mut e, 0, (blocked + 16, -8), (0, 0));
        let fp = layout(&mut e, 0, (0, 0), (blocked + 16, -16));
        for (list, signature) in [
            (blocked, "(I)V"),
            (stack, "(I)V"),
            (gp, "(J)V"),
            (fp, "(F)V"),
        ] {
            assert!(matches!(
                read(&e, list, signature),
                Err(Error::Unicorn(uc_error::READ_PROT))
            ));
        }
    }
}
