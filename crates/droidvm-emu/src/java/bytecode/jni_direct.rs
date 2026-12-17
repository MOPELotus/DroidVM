//! Android AAPCS64 direct variadic `Call*Method`, excluding V and A.
//! ART Android 16 `runtime/reflection.cc`, `ArgArray::BuildArgArrayFromVarArgs`.
use super::Register;
use crate::{java::Type, Engine, Error, RegisterARM64};

const FP: [RegisterARM64; 8] = [
    RegisterARM64::D0,
    RegisterARM64::D1,
    RegisterARM64::D2,
    RegisterARM64::D3,
    RegisterARM64::D4,
    RegisterARM64::D5,
    RegisterARM64::D6,
    RegisterARM64::D7,
];

pub(super) fn decode(
    engine: &Engine,
    parameters: &[Type],
    first_gp: u32,
) -> Result<Vec<Register>, Error> {
    // The three or four named arguments consume only general purpose registers.
    // Both banks spill into one stream of eight-byte slots in declaration order.
    let mut gp = first_gp..8;
    let mut fp = FP.into_iter();
    let sp = engine.uc.reg_read(RegisterARM64::SP)?;
    let mut offset = 0_u64;
    let mut stack = || -> Result<u64, Error> {
        if sp & 15 != 0 {
            return Err(Error::JniContext("unaligned AAPCS64 argument stack".into()));
        }
        let address = sp
            .checked_add(offset)
            .ok_or_else(|| Error::JniContext("AAPCS64 argument stack address overflow".into()))?;
        offset += 8;
        engine.read_u64(address)
    };
    let mut arguments = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        let raw = if matches!(parameter, Type::Primitive(b'F' | b'D')) {
            match fp.next() {
                Some(reg) => engine.uc.reg_read(reg)?,
                None => stack()?,
            }
        } else {
            match gp.next() {
                Some(index) => engine.reg(index)?,
                None => stack()?,
            }
        };
        match parameter {
            // ART appends the promoted jint without further narrowing.
            Type::Primitive(b'Z' | b'B' | b'C' | b'S' | b'I') => {
                arguments.push(Register::Word(raw as u32));
            }
            Type::Primitive(b'F') => {
                arguments.push(Register::Word((f64::from_bits(raw) as f32).to_bits()));
            }
            Type::Primitive(b'D' | b'J') => {
                arguments.push(Register::Word(raw as u32));
                arguments.push(Register::Word((raw >> 32) as u32));
            }
            Type::Array(..) | Type::Object(_) => arguments.push(Register::Reference(
                crate::jni::resolve_reference(engine, raw)?,
            )),
            Type::Primitive(_) => {
                return Err(Error::JniContext("invalid JNI parameter type".into()))
            }
        }
    }
    Ok(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::Descriptor;
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    use Register::{Reference, Word};

    fn call(engine: &Engine, descriptor: &str) -> Result<Vec<Register>, Error> {
        decode(engine, &Descriptor::parse(descriptor)?.parameters, 3)
    }

    #[test]
    fn independent_banks_preserve_promotions_references_and_wide_order() {
        let mut engine = Engine::new().unwrap();
        assert_eq!(call(&engine, "()V").unwrap(), Vec::new());
        for (index, value) in [0x102, 0xffff_ff80, 0xfedc, 0xffff_8000, 0x1234_5678_u64]
            .into_iter()
            .enumerate()
        {
            engine
                .uc
                .reg_write(
                    crate::reg_x(index as u32 + 3),
                    0xdead_beef_0000_0000 | value,
                )
                .unwrap();
        }
        // D0 aliases the low half of Q0. Its upper half must not affect the read.
        let mut q0 = [0xa5; 16];
        q0[..8].copy_from_slice(&(-1.25_f64).to_le_bytes());
        engine.uc.reg_write_long(RegisterARM64::Q0, &q0).unwrap();
        engine
            .uc
            .reg_write(RegisterARM64::D1, 0x7ff8_aabb_1122_3344)
            .unwrap();
        let sp = engine.alloc_data(32, 16).unwrap();
        engine.uc.reg_write(RegisterARM64::SP, sp).unwrap();
        engine.write_u64(sp, 0x1234_abcd_89ab_cdef).unwrap();
        let array = crate::java::arrays::allocate(&mut engine, "Example", "[B", 1).unwrap();
        engine.write_u64(sp + 8, array).unwrap();
        engine.write_u64(sp + 16, 0).unwrap();
        assert_eq!(
            call(&engine, "(ZBFCSIJD[BLjava/lang/Object;)V").unwrap(),
            [
                Word(0x102),
                Word(0xffff_ff80),
                Word((-1.25_f32).to_bits()),
                Word(0xfedc),
                Word(0xffff_8000),
                Word(0x1234_5678),
                Word(0x89ab_cdef),
                Word(0x1234_abcd),
                Word(0x1122_3344),
                Word(0x7ff8_aabb),
                Reference(array),
                Reference(0),
            ]
        );
    }

    #[test]
    fn floating_spill_leaves_gp_available_and_shares_the_stack_cursor() {
        let mut engine = Engine::new().unwrap();
        for (index, reg) in FP.into_iter().enumerate() {
            engine
                .uc
                .reg_write(reg, f64::from(index as u32).to_bits())
                .unwrap();
        }
        for index in 3..8 {
            engine
                .uc
                .reg_write(crate::reg_x(index), u64::from(index))
                .unwrap();
        }
        let sp = engine.alloc_data(32, 16).unwrap();
        engine.uc.reg_write(RegisterARM64::SP, sp).unwrap();
        engine.write_u64(sp, (-0.0_f64).to_bits()).unwrap();
        engine.write_u64(sp + 8, 0xfeed_face_0123_4567).unwrap();
        engine.write_u64(sp + 16, 0x4000_0000_0000_0001).unwrap();
        let mut expected: Vec<_> = (0_u8..8).map(|n| Word(f32::from(n).to_bits())).collect();
        expected.extend([
            Word(0x8000_0000),
            Word(3),
            Word(4),
            Word(5),
            Word(6),
            Word(7),
            Word(0x0123_4567),
            Word(1),
            Word(0x4000_0000),
        ]);
        assert_eq!(call(&engine, "(FFFFFFFFFIIIIIID)V").unwrap(), expected);
    }

    #[test]
    fn stack_access_starts_with_the_first_spilled_argument() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine.uc.mem_map(page, crate::PAGE, Prot::WRITE).unwrap();
        engine.uc.reg_write(RegisterARM64::SP, page).unwrap();
        assert_eq!(call(&engine, "(IIIIIDDDDDDDD)V").unwrap().len(), 21);
        for descriptor in ["(IIIIII)V", "(FFFFFFFFF)V"] {
            assert!(matches!(
                call(&engine, descriptor),
                Err(Error::Unicorn(uc_error::READ_PROT))
            ));
        }
        engine.uc.reg_write(RegisterARM64::SP, page + 8).unwrap();
        assert!(matches!(
            call(&engine, "(IIIIII)V"),
            Err(Error::JniContext(_))
        ));
    }
}
