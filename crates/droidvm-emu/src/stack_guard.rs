//! Main-thread `AArch64` stack protector bootstrap, not a complete bionic TCB/TLS image.
use crate::{Engine, Error, TLS_BASE};
const SLOT: u64 = 5;
pub(crate) fn initialize_main(engine: &mut Engine) -> Result<(), Error> {
    initialize_from(engine, |bytes| {
        getrandom::getrandom(bytes)
            .map_err(|error| Error::GuestAbort(format!("stack guard entropy unavailable: {error}")))
    })
}
fn initialize_from(
    engine: &mut Engine,
    mut source: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut bytes = [0_u8; 8];
    source(&mut bytes)?;
    // Android uses all uintptr_t bytes; do not impose glibc's low-byte mask.
    engine.write(TLS_BASE + SLOT * 8, &bytes)?;
    if let Some(&cell) = engine.imports.get("__stack_chk_guard") {
        engine.write(cell, &bytes)?;
    }
    engine.initial_stack_guard = u64::from_le_bytes(bytes);
    Ok(())
}
pub(crate) fn data(engine: &mut Engine) -> Result<u64, Error> {
    if let Some(&cell) = engine.imports.get("__stack_chk_guard") {
        return Ok(cell);
    }
    let cell = engine.alloc_data(8, 8)?;
    engine.write_u64(cell, engine.initial_stack_guard)?;
    engine.imports.insert("__stack_chk_guard".into(), cell);
    Ok(cell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::uc_error;
    const SAMPLE: [u8; 8] = [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01];
    #[test]
    fn tls_and_global_guard_start_with_the_same_full_entropy_bytes_and_distinct_storage() {
        let mut engine = Engine::new().unwrap();
        let mut calls = 0;
        initialize_from(&mut engine, |bytes| {
            calls += 1;
            assert_eq!(bytes.len(), 8);
            bytes.copy_from_slice(&SAMPLE);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(
            engine.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap(),
            TLS_BASE
        );
        assert_eq!(engine.read(TLS_BASE + 40, 8).unwrap(), SAMPLE);
        assert_eq!(engine.read(TLS_BASE + 32, 8).unwrap(), [0; 8]);
        assert_eq!(engine.read(TLS_BASE + 48, 8).unwrap(), [0; 8]);
        let global = engine.data_import("__stack_chk_guard").unwrap();
        assert_ne!(global, TLS_BASE + 40);
        assert_eq!(engine.read(global, 8).unwrap(), SAMPLE);
        assert_eq!(engine.data_import("__stack_chk_guard").unwrap(), global);
        // The global and a thread's copied guard are not aliases or automatically refreshed by lookup.
        engine.write_u64(global, 17).unwrap();
        assert_eq!(engine.data_import("__stack_chk_guard").unwrap(), global);
        assert_eq!(engine.read_u64(global).unwrap(), 17);
        assert_eq!(engine.read(TLS_BASE + 40, 8).unwrap(), SAMPLE);
    }
    #[test]
    fn entropy_failure_does_not_replace_an_existing_guard_with_zero_or_partial_data() {
        let mut engine = Engine::new().unwrap();
        let global = engine.data_import("__stack_chk_guard").unwrap();
        let before = engine.initial_stack_guard;
        assert!(initialize_from(&mut engine, |bytes| {
            bytes[0] = 9;
            Err(Error::GuestAbort("entropy unavailable".into()))
        })
        .is_err());
        assert_eq!(engine.initial_stack_guard, before);
        assert_eq!(engine.read_u64(global).unwrap(), before);
        assert_eq!(engine.read_u64(TLS_BASE + 40).unwrap(), before);
    }
    #[test]
    fn real_arm64_guard_load_and_stack_check_returns_normally_or_aborts_without_continuation() {
        for corrupt in [false, true] {
            let mut engine = Engine::new().unwrap();
            initialize_from(&mut engine, |bytes| {
                bytes.copy_from_slice(&SAMPLE);
                Ok(())
            })
            .unwrap();
            let global = engine.data_import("__stack_chk_guard").unwrap();
            let failure = engine.import_stub("__stack_chk_fail").unwrap();
            let checkpoint = engine.alloc_data(4, 4).unwrap();
            engine.write_u32(checkpoint, 0).unwrap();
            for (reg, value) in [
                (RegisterARM64::X23, global),
                (RegisterARM64::X24, failure),
                (RegisterARM64::X25, checkpoint),
            ] {
                engine.uc.reg_write(reg, value).unwrap();
            }
            // LLVM-assembled probe: MRS TPIDR_EL0, load slot 5, compare global,
            // save/reload a stack canary, and call the noreturn failure import on mismatch.
            let mut words = [
                0xa9be_7bfd,
                0xd53b_d048,
                0xf940_1509,
                0xf940_02ea,
                0xeb0a_013f,
                0x5400_0141,
                0xf900_0be9,
                0xd503_201f,
                0xf940_0bea,
                0xeb0a_013f,
                0x5400_00a1,
                0x5280_00c0,
                0x72a0_0020,
                0xa8c2_7bfd,
                0xd65f_03c0,
                0xd63f_0300,
                0x5280_0029,
                0xb900_0329,
                0x5280_00c0,
                0x72a0_0020,
                0xa8c2_7bfd,
                0xd65f_03c0,
            ];
            if corrupt {
                words[7] = 0xf900_0bff;
            } // str xzr,[sp,#16]
            let base = engine.words_stub(&words).unwrap();
            engine.export("JNI_OnLoad", base);
            let result = engine.run_onload(&Module {
                name: "stack-guard.so".into(),
                base,
                size: 88,
            });
            if corrupt {
                assert!(matches!(result,Err(Error::GuestAbort(name)) if name=="__stack_chk_fail"));
            } else {
                result.unwrap();
            }
            assert_eq!(engine.read(checkpoint, 4).unwrap(), 0_u32.to_le_bytes());
        }
    }
    #[test]
    fn main_tls_mapping_is_nonexecutable() {
        let mut engine = Engine::new().unwrap();
        engine.write_u32(TLS_BASE, 0xd65f_03c0).unwrap();
        engine.export("JNI_OnLoad", TLS_BASE);
        assert!(matches!(
            engine.run_onload(&Module {
                name: "tls-data.so".into(),
                base: TLS_BASE,
                size: 4
            }),
            Err(Error::Execution {
                source: uc_error::FETCH_PROT,
                ..
            })
        ));
    }
}
