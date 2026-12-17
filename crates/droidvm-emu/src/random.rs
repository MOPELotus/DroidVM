//! arc4random ABI backed by the operating system entropy source.
use crate::{Engine, Error};

pub fn supports(name: &str) -> bool {
    matches!(name, "arc4random" | "arc4random_buf" | "arc4random_uniform")
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    dispatch(engine, name, |bytes| {
        getrandom::getrandom(bytes)
            .map_err(|error| Error::GuestAbort(format!("OS entropy unavailable: {error}")))
    })
}

fn word(source: &mut impl FnMut(&mut [u8]) -> Result<(), Error>) -> Result<u32, Error> {
    let mut bytes = [0; 4];
    source(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub(crate) fn uniform(
    bound: u32,
    source: &mut impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<u32, Error> {
    if bound < 2 {
        return Ok(0);
    }
    // Reject the incomplete low bucket; modulo is unbiased on the remaining range.
    let minimum = bound.wrapping_neg() % bound;
    loop {
        let value = word(source)?;
        if value >= minimum {
            return Ok(value % bound);
        }
    }
}

fn dispatch(
    engine: &mut Engine,
    name: &str,
    mut source: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    match name {
        "arc4random" => {
            let value = word(&mut source)?;
            engine.set_ret(u64::from(value))
        }
        "arc4random_uniform" => {
            let bound = engine.reg(0)? as u32;
            let value = uniform(bound, &mut source)?;
            engine.set_ret(u64::from(value))
        }
        "arc4random_buf" => {
            let address = engine.reg(0)?;
            let len = engine.reg(1)?;
            address
                .checked_add(len)
                .ok_or_else(|| Error::GuestAbort("random buffer address overflow".into()))?;
            let mut buffer = [0; 4096];
            crate::libc_memory::access(engine, address, len, true)?;
            let mut offset = 0;
            while offset < len {
                let size = (len - offset).min(buffer.len() as u64) as usize;
                source(&mut buffer[..size])?;
                crate::libc_memory::write(engine, address + offset, &buffer[..size])?;
                offset += size as u64;
            }
            // void result; the caller must not depend on a return register value.
            engine.set_ret(0)
        }
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};

    #[test]
    fn uniform_rejects_biased_tail_and_handles_full_u32_bounds() {
        let mut values = [0_u32, 5, 6].into_iter();
        let mut calls = 0;
        let result = uniform(10, &mut |bytes| {
            calls += 1;
            bytes.copy_from_slice(&values.next().unwrap().to_le_bytes());
            Ok(())
        })
        .unwrap();
        assert_eq!(result, 6);
        assert_eq!(calls, 3);
        for bound in [0, 1] {
            assert_eq!(
                uniform(bound, &mut |_| panic!("no entropy required")).unwrap(),
                0
            );
        }
        assert_eq!(
            uniform(u32::MAX, &mut |bytes| {
                bytes.copy_from_slice(&u32::MAX.to_le_bytes());
                Ok(())
            })
            .unwrap(),
            0
        );
        assert_eq!(
            uniform(16, &mut |bytes| {
                bytes.copy_from_slice(&u32::MAX.to_le_bytes());
                Ok(())
            })
            .unwrap(),
            15
        );
    }

    #[test]
    fn buffer_is_chunked_preserves_canaries_and_propagates_entropy_failure() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(8208, 8).unwrap();
        engine.write(pointer, &[0xaa; 8208]).unwrap();
        engine.set_ret(pointer + 8).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 8193).unwrap();
        let mut sizes = Vec::new();
        dispatch(&mut engine, "arc4random_buf", |bytes| {
            sizes.push(bytes.len());
            bytes.fill(0x3c);
            Ok(())
        })
        .unwrap();
        assert_eq!(sizes, [4096, 4096, 1]);
        assert_eq!(engine.read(pointer, 8).unwrap(), [0xaa; 8]);
        assert_eq!(engine.read(pointer + 8, 8193).unwrap(), vec![0x3c; 8193]);
        assert_eq!(engine.read(pointer + 8201, 7).unwrap(), [0xaa; 7]);
        engine.set_ret(pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 8).unwrap();
        assert!(matches!(
            dispatch(&mut engine, "arc4random_buf", |_| Err(Error::GuestAbort(
                "test entropy failure".into()
            ))),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(engine.read(pointer, 8).unwrap(), [0xaa; 8]);
    }

    #[test]
    fn invalid_and_zero_length_buffers_do_not_consume_entropy() {
        let mut engine = Engine::new().unwrap();
        for (address, len) in [(0, 0), (u64::MAX, 0)] {
            engine.set_ret(address).unwrap();
            engine.uc.reg_write(RegisterARM64::X1, len).unwrap();
            dispatch(&mut engine, "arc4random_buf", |_| panic!("empty request")).unwrap();
        }
        for (address, len) in [(1, 4), (u64::MAX, 4)] {
            engine.set_ret(address).unwrap();
            engine.uc.reg_write(RegisterARM64::X1, len).unwrap();
            assert!(
                dispatch(&mut engine, "arc4random_buf", |_| panic!("invalid request")).is_err()
            );
        }
        dispatch(&mut engine, "arc4random", |bytes| {
            bytes.copy_from_slice(&u32::MAX.to_le_bytes());
            Ok(())
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::from(u32::MAX));
    }

    #[test]
    fn random_buffer_checks_write_permissions_and_does_not_cross_a_guard() {
        use unicorn_engine::{uc_error, unicorn_const::Prot};
        let mut engine = Engine::new().unwrap();
        let base = 0x7900_0000;
        for (offset, permission) in [
            (0, Prot::WRITE),
            (crate::PAGE, Prot::READ),
            (2 * crate::PAGE, Prot::NONE),
        ] {
            engine
                .uc
                .mem_map(base + offset, crate::PAGE, permission)
                .unwrap();
        }
        engine.set_ret(base).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 16).unwrap();
        dispatch(&mut engine, "arc4random_buf", |bytes| {
            bytes.fill(0x5a);
            Ok(())
        })
        .unwrap();
        assert_eq!(engine.uc.mem_read_as_vec(base, 16).unwrap(), [0x5a; 16]);
        for address in [
            base + crate::PAGE,
            base + 2 * crate::PAGE,
            base + crate::PAGE - 8,
        ] {
            engine.set_ret(address).unwrap();
            engine.uc.reg_write(RegisterARM64::X1, 16).unwrap();
            assert!(matches!(
                dispatch(&mut engine, "arc4random_buf", |_| panic!(
                    "protected destination must not request entropy"
                )),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
        }
        assert_eq!(
            engine
                .uc
                .mem_read_as_vec(base + crate::PAGE - 8, 8)
                .unwrap(),
            [0; 8]
        );
        assert_eq!(engine.read(base + crate::PAGE, 16).unwrap(), [0; 16]);
        assert_eq!(
            engine
                .uc
                .mem_read_as_vec(base + 2 * crate::PAGE, 16)
                .unwrap(),
            [0; 16]
        );
    }

    #[test]
    fn guest_import_uses_os_entropy_and_returns_a_u32() {
        let mut engine = Engine::new().unwrap();
        let random = engine.import_stub("arc4random").unwrap();
        engine.uc.reg_write(RegisterARM64::X20, random).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xd63f_0280, // save LR; blr x20
            0xaa00_03f3, // mov x19,x0
            0xd280_00c0,
            0xf2a0_0020, // JNI 1.6
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "random.so".into(),
                base,
                size: 28,
            })
            .unwrap();
        assert!(u32::try_from(engine.uc.reg_read(RegisterARM64::X19).unwrap()).is_ok());
    }
}
