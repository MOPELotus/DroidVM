//! ARM64 JNI `MethodA` argument slots. Android 16 `libnativehelper/include_jni/jni.h`
//! and `art/runtime/reflection.cc` (`ArgArray::BuildArgArrayFromJValues`, `AppendWide`).
use super::Register;
use crate::{java::Type, Engine, Error};

fn member<const N: usize>(engine: &Engine, address: u64) -> Result<[u8; N], Error> {
    engine
        .read(address, N)?
        .try_into()
        .map_err(|_| Error::InvalidJavaMethod("truncated JNI jvalue member".into()))
}

/// Each parameter consumes one eight-byte union, even if its DEX representation
/// takes two registers. Only read the active member. Frame preparation checks
/// reference assignability after decoding the full guest handle.
pub(super) fn decode(
    engine: &Engine,
    values: u64,
    parameters: &[Type],
) -> Result<Vec<Register>, Error> {
    if values == 0 && !parameters.is_empty() {
        return Err(Error::InvalidJavaMethod("null JNI argument array".into()));
    }
    let mut registers = Vec::with_capacity(parameters.len());
    let mut slot = values;
    for (i, parameter) in parameters.iter().enumerate() {
        if i != 0 {
            slot = slot
                .checked_add(8)
                .ok_or_else(|| Error::InvalidJavaMethod("JNI argument address overflow".into()))?;
        }
        let word = match parameter {
            Type::Primitive(b'Z') => u32::from(member::<1>(engine, slot)?[0]),
            Type::Primitive(b'B') => i8::from_le_bytes(member(engine, slot)?) as u32,
            Type::Primitive(b'C') => u32::from(u16::from_le_bytes(member(engine, slot)?)),
            Type::Primitive(b'S') => i16::from_le_bytes(member(engine, slot)?) as u32,
            Type::Primitive(b'I' | b'F') => u32::from_le_bytes(member(engine, slot)?),
            Type::Primitive(b'J' | b'D') => {
                let bits = engine.read_u64(slot)?;
                registers.push(Register::Word(bits as u32));
                (bits >> 32) as u32
            }
            Type::Object(_) | Type::Array(_, _) => {
                registers.push(Register::Reference(crate::jni::resolve_reference(
                    engine,
                    engine.read_u64(slot)?,
                )?));
                continue;
            }
            Type::Primitive(_) => {
                return Err(Error::InvalidJavaType("invalid JNI parameter kind".into()))
            }
        };
        registers.push(Register::Word(word));
    }
    Ok(registers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::Descriptor;
    use unicorn_engine::unicorn_const::Prot;
    use Register::{Reference, Word};

    #[test]
    fn mixed_slots_use_member_widths_and_preserve_raw_floating_point_bits() {
        let mut engine = Engine::new().unwrap();
        let descriptor = Descriptor::parse("(ZBCSIFJDLjava/lang/Object;[[BI)V").unwrap();
        let text = engine.new_string("example").unwrap();
        let slots = [
            0xaaaa_aaaa_aaaa_aafe_u64, // unsigned jboolean, no CheckJNI normalization
            0xbbbb_bbbb_bbbb_bb80,
            0xcccc_cccc_cccc_fedc,
            0xdddd_dddd_dddd_8001,
            0xeeee_eeee_8172_6354,
            0xffff_ffff_7fc1_23ab,
            0x8877_6655_4433_2211,
            0xfff8_7654_3210_dcba,
            text,
            0,
            0xcccc_cccc_0000_0007,
        ];
        let address = engine.alloc_data(8 * slots.len() as u64, 8).unwrap();
        for (i, slot) in slots.into_iter().enumerate() {
            engine.write_u64(address + 8 * i as u64, slot).unwrap();
        }
        let registers = decode(&engine, address, &descriptor.parameters).unwrap();
        assert_eq!(registers.len(), descriptor.parameter_units);
        assert_eq!(
            registers,
            [
                Word(0xfe),
                Word(0xffff_ff80),
                Word(0xfedc),
                Word(0xffff_8001),
                Word(0x8172_6354),
                Word(0x7fc1_23ab),
                Word(0x4433_2211),
                Word(0x8877_6655),
                Word(0x3210_dcba),
                Word(0xfff8_7654),
                Reference(text),
                Reference(0),
                Word(7),
            ]
        );
    }

    #[test]
    fn object_and_array_arguments_retain_their_actual_vm_identity() {
        let mut engine = Engine::new().unwrap();
        let text = engine.new_string("example").unwrap();
        let array = crate::java::arrays::allocate(&mut engine, "Example", "[[B", 2).unwrap();
        let descriptor = Descriptor::parse("(Ljava/lang/String;[[B)V").unwrap();
        let address = engine.alloc_data(16, 8).unwrap();
        engine.write_u64(address, text).unwrap();
        engine.write_u64(address + 8, array).unwrap();
        assert_eq!(
            decode(&engine, address, &descriptor.parameters).unwrap(),
            [Reference(text), Reference(array)]
        );
    }

    #[test]
    fn active_members_must_fit_readable_memory_but_do_not_read_union_padding() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        let end = page + crate::PAGE;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        engine.write(end - 8, &[0xff; 8]).unwrap();
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ)
            .unwrap();
        for (kind, width) in [(b'Z', 1), (b'C', 2), (b'F', 4), (b'J', 8)] {
            let parameters = [Type::Primitive(kind)];
            decode(&engine, end - width, &parameters).unwrap();
            assert!(matches!(
                decode(&engine, end - width + 1, &parameters),
                Err(Error::Unicorn(unicorn_engine::uc_error::READ_UNMAPPED))
            ));
        }
        engine.uc.mem_map(end, crate::PAGE, Prot::WRITE).unwrap();
        assert!(matches!(
            decode(
                &engine,
                end - 8,
                &[Type::Primitive(b'B'), Type::Primitive(b'S')]
            ),
            Err(Error::Unicorn(unicorn_engine::uc_error::READ_PROT))
        ));
    }

    #[test]
    fn empty_lists_ignore_the_pointer_and_invalid_nonempty_lists_fail() {
        let engine = Engine::new().unwrap();
        for address in [0, u64::MAX] {
            assert_eq!(decode(&engine, address, &[]).unwrap(), Vec::new());
            assert!(decode(&engine, address, &[Type::Primitive(b'D')]).is_err());
        }
        assert!(matches!(
            decode(&engine, 1, &[Type::Primitive(b'V')]),
            Err(Error::InvalidJavaType(_))
        ));
    }
}
