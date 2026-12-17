//! Android 16 alternate signal-stack storage and `AArch64` shadow call stack bootstrap.
//! Signal delivery and public sigaltstack/query APIs remain unavailable.
use crate::{libc_memory, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::unicorn_const::Prot;

const GUARD: u64 = crate::thread_mapping::GUARD_SIZE;
const ALT_BYTES: u64 = 32 * 1024;
const SCS_BYTES: u64 = 16 * 1024;
const SCS_REGION: u64 = 16 * 1024 * 1024;
const MAIN_ALT: u64 = 0x7f20_0000;
const MAIN_SCS: u64 = 0x9000_0000;

pub(crate) fn initialize_main(e: &mut Engine) -> Result<(), Error> {
    let record = crate::tls::current_thread(e)?;
    initialize_native(e, record, MAIN_ALT, MAIN_SCS)
}

pub(crate) fn initialize_native(
    e: &mut Engine,
    record: u64,
    alt: u64,
    scs: u64,
) -> Result<(), Error> {
    initialize(e, record, alt, scs, |bytes| {
        getrandom::getrandom(bytes).map_err(|error| {
            Error::GuestAbort(format!("shadow stack entropy unavailable: {error}"))
        })
    })
}
fn initialize(
    e: &mut Engine,
    record: u64,
    alternate: u64,
    shadow_region: u64,
    mut entropy: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    if e.alternate_stacks.contains_key(&e.current_tid) {
        return Err(Error::Allocation(
            "additional stacks already initialized for this guest TID".into(),
        ));
    }
    if alternate & (PAGE - 1) != 0 || shadow_region & (PAGE - 1) != 0 {
        return Err(Error::Allocation(
            "additional stack mappings must be page aligned".into(),
        ));
    }
    alternate
        .checked_add(GUARD + ALT_BYTES)
        .ok_or_else(|| Error::Allocation("alternate stack address overflow".into()))?;
    let shadow_end = shadow_region
        .checked_add(SCS_REGION)
        .ok_or_else(|| Error::Allocation("shadow guard address overflow".into()))?;
    let shadow_aligned = shadow_region
        .checked_add(SCS_BYTES - 1)
        .map(|v| v & !(SCS_BYTES - 1))
        .ok_or_else(|| Error::Allocation("shadow stack alignment overflow".into()))?;
    let fields = record
        .checked_add(128)
        .ok_or_else(|| Error::Allocation("additional stack record overflow".into()))?;
    libc_memory::access(e, fields, 16, true)?;
    e.alternate_stacks
        .try_reserve(1)
        .map_err(|_| Error::Allocation("alternate-stack registry allocation failed".into()))?;
    // Match bionic's getpid()==1 exception, otherwise use unbiased OS-backed selection.
    let offset = if e.process_id == 1 {
        0
    } else {
        u64::from(crate::random::uniform(
            (SCS_REGION / SCS_BYTES - 1) as u32,
            &mut entropy,
        )?) * SCS_BYTES
    };
    let shadow = shadow_aligned + offset;
    if shadow + SCS_BYTES + PAGE > shadow_end {
        return Err(Error::Allocation(
            "shadow stack lacks a trailing guard page".into(),
        ));
    }
    e.uc.mem_map(alternate, GUARD + ALT_BYTES, Prot::NONE)?;
    if let Err(error) =
        e.uc.mem_protect(alternate + GUARD, ALT_BYTES, Prot::READ | Prot::WRITE)
    {
        e.uc.mem_unmap(alternate, GUARD + ALT_BYTES)?;
        return Err(error.into());
    }
    if let Err(error) = e.uc.mem_map(shadow_region, SCS_REGION, Prot::NONE) {
        e.uc.mem_unmap(alternate, GUARD + ALT_BYTES)?;
        return Err(error.into());
    }
    if let Err(error) =
        e.uc.mem_protect(shadow, SCS_BYTES, Prot::READ | Prot::WRITE)
    {
        e.uc.mem_unmap(shadow_region, SCS_REGION)?;
        e.uc.mem_unmap(alternate, GUARD + ALT_BYTES)?;
        return Err(error.into());
    }
    // Record only the guard-region address; the actual SCS pointer lives solely in X18.
    e.write_u64(fields, alternate)?;
    e.write_u64(fields + 8, shadow_region)?;
    e.alternate_stacks
        .insert(e.current_tid, (alternate + GUARD, ALT_BYTES));
    e.uc.reg_write(RegisterARM64::X18, shadow)?;
    Ok(())
}

pub(crate) fn release_alternate(e: &mut Engine, record: u64, base: u64) -> Result<(), Error> {
    if e.alternate_stacks.get(&e.current_tid) != Some(&(base + GUARD, ALT_BYTES))
        || e.read_u64(record + 128)? != base
    {
        return Err(Error::Scheduler("inconsistent alternate stack".into()));
    }
    e.uc.mem_unmap(base, GUARD + ALT_BYTES)?;
    e.alternate_stacks.remove(&e.current_tid);
    e.write_u64(record + 128, 0)
}
pub(crate) fn release_shadow(e: &mut Engine, base: u64) -> Result<(), Error> {
    e.uc.mem_unmap(base, SCS_REGION)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Module;
    use unicorn_engine::uc_error;
    #[test]
    fn main_additional_stack_mappings_and_registration_match_native_fields() {
        let mut e = Engine::new().unwrap();
        let record = crate::tls::current_thread(&e).unwrap();
        assert_eq!(e.read_u64(record + 128).unwrap(), MAIN_ALT);
        assert_eq!(e.read_u64(record + 136).unwrap(), MAIN_SCS);
        assert_eq!(e.alternate_stacks[&1], (MAIN_ALT + GUARD, ALT_BYTES));
        assert_eq!(e.uc.reg_read(RegisterARM64::X18).unwrap(), MAIN_SCS);
        assert_eq!(
            e.read(MAIN_ALT + GUARD, ALT_BYTES as usize).unwrap(),
            vec![0; ALT_BYTES as usize]
        );
        assert_eq!(
            e.read(MAIN_SCS, SCS_BYTES as usize).unwrap(),
            vec![0; SCS_BYTES as usize]
        );
        for pointer in [
            MAIN_ALT,
            MAIN_ALT + GUARD - 1,
            MAIN_SCS + SCS_BYTES,
            MAIN_SCS + SCS_REGION - 1,
        ] {
            assert!(matches!(
                e.read(pointer, 1),
                Err(Error::Unicorn(uc_error::READ_PROT))
            ));
            assert!(matches!(
                e.write(pointer, &[1]),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
        }
    }
    #[test]
    fn shadow_pointer_is_aligned_randomized_for_non_init_pid_and_not_stored_in_record() {
        let mut e = Engine::new().unwrap();
        e.process_id = 42;
        let (record, _) = crate::tls::install_test_context(&mut e, 2);
        let mut calls = 0;
        initialize(&mut e, record, 0x8200_0000, 0xa000_1000, |bytes| {
            calls += 1;
            bytes.copy_from_slice(&5_u32.to_le_bytes());
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(e.uc.reg_read(RegisterARM64::X18).unwrap(), 0xa001_8000);
        assert_eq!(e.read_u64(record + 136).unwrap(), 0xa000_1000);
        assert!(matches!(
            e.read(0xa001_7fff, 1),
            Err(Error::Unicorn(uc_error::READ_PROT))
        ));
        assert!(matches!(
            e.read(0xa001_c000, 1),
            Err(Error::Unicorn(uc_error::READ_PROT))
        ));
    }
    #[test]
    fn shadow_guard_collision_rolls_back_alternate_mapping_and_does_not_publish_state() {
        let mut e = Engine::new().unwrap();
        let (record, _) = crate::tls::install_test_context(&mut e, 2);
        let before = e.uc.reg_read(RegisterARM64::X18).unwrap();
        assert!(
            initialize(&mut e, record, 0x8200_0000, MAIN_SCS, |_| panic!(
                "PID 1 does not draw entropy"
            ))
            .is_err()
        );
        assert!(!e.alternate_stacks.contains_key(&2));
        assert_eq!(e.read_u64(record + 128).unwrap(), 0);
        assert_eq!(e.read_u64(record + 136).unwrap(), 0);
        assert_eq!(e.uc.reg_read(RegisterARM64::X18).unwrap(), before);
        assert!(matches!(
            e.read(0x8200_0000, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    #[test]
    fn entropy_failure_and_invalid_record_fail_before_publishing_stack_mappings() {
        let mut e = Engine::new().unwrap();
        e.process_id = 42;
        let (record, _) = crate::tls::install_test_context(&mut e, 2);
        assert!(matches!(
            initialize(&mut e, record, 0x8200_0000, 0xa000_0000, |_| Err(
                Error::GuestAbort("test entropy failure".into())
            )),
            Err(Error::GuestAbort(_))
        ));
        assert!(initialize(&mut e, 0, 0x8200_0000, 0xa000_0000, |_| panic!(
            "invalid record must not draw entropy"
        ))
        .is_err());
        assert_eq!(e.read_u64(record + 128).unwrap(), 0);
        assert_eq!(e.read_u64(record + 136).unwrap(), 0);
        assert!(!e.alternate_stacks.contains_key(&2));
        assert!(matches!(
            e.read(0x8200_0000, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        assert!(matches!(
            e.read(0xa000_0000, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    #[test]
    fn native_shadow_prologue_preserves_return_address_and_overflow_faults() {
        for overflow in [false, true] {
            let mut e = Engine::new().unwrap();
            let function = e.import_stub("pthread_self").unwrap();
            e.uc.reg_write(RegisterARM64::X20, function).unwrap();
            let initial = MAIN_SCS + if overflow { SCS_BYTES - 8 } else { 0 };
            e.uc.reg_write(RegisterARM64::X18, initial).unwrap();
            let base = e
                .words_stub(if overflow {
                    &[0xf800_865e, 0xf800_865e, 0xd280_0033, 0xd65f_03c0]
                } else {
                    &[
                        0xf800_865e,
                        0xd63f_0280,
                        0xaa00_03f5,
                        0xd280_00c0,
                        0xf2a0_0020,
                        0xf85f_8e5e,
                        0xd65f_03c0,
                    ]
                })
                .unwrap();
            e.export("JNI_OnLoad", base);
            let result = e.run_onload(&Module {
                name: "shadow-stack.so".into(),
                base,
                size: if overflow { 16 } else { 28 },
            });
            if overflow {
                assert!(matches!(
                    result,
                    Err(Error::Execution {
                        source: uc_error::WRITE_PROT,
                        ..
                    })
                ));
                assert_eq!(e.uc.reg_read(RegisterARM64::X19).unwrap(), 0);
            } else {
                result.unwrap();
                assert_eq!(e.uc.reg_read(RegisterARM64::X18).unwrap(), initial);
                assert_eq!(
                    e.uc.reg_read(RegisterARM64::X21).unwrap(),
                    crate::tls::current_thread(&e).unwrap()
                );
                assert_eq!(e.read_u64(MAIN_SCS).unwrap(), e.done_stub);
            }
        }
        let mut e = Engine::new().unwrap();
        let stack = crate::STACK_TOP - 16;
        e.write_u32(stack, 0xd65f_03c0).unwrap();
        assert_eq!(
            e.uc.emu_start(stack, stack + 4, 0, 1),
            Err(uc_error::FETCH_PROT)
        );
    }
}
