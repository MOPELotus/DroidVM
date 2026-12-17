//! Android 16 `AArch64` C++ guard state in guest memory.
//! Reference: bionic `android-16.0.0_r1/libc/bionic/__cxa_guard.cpp`.
use crate::{scheduler::Wait, Engine, Error};
const NOT_STARTED: u32 = 0;
const COMPLETE: u32 = 1;
const UNDERWAY: u32 = 0x100;
const WAITERS: u32 = 0x200;
pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "__cxa_guard_acquire" | "__cxa_guard_release" | "__cxa_guard_abort"
    )
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if !supports(name) {
        return Err(Error::UnsupportedImport(name.into()));
    }
    let address = engine.reg(0)?;
    if address == 0 || address % 8 != 0 {
        return Err(Error::CxxGuard(
            "AArch64 guard must be non-null and 8-byte aligned".into(),
        ));
    }
    let state = u32::from_le_bytes(engine.read(address, 4)?.try_into().unwrap());
    match name {
        "__cxa_guard_acquire" => {
            // Each dispatch is atomic relative to the other guest contexts.
            // Retry the load after a wake: an abort permits a fresh initializer,
            // while a release makes every subsequent caller skip construction.
            let _ = engine.scheduler.take_retry(Wait::Guard(address));
            match state {
                COMPLETE => engine.set_ret(0),
                NOT_STARTED => {
                    engine.write_u32(address, UNDERWAY)?;
                    engine.set_ret(1)
                }
                UNDERWAY | WAITERS => {
                    if state == UNDERWAY {
                        engine.write_u32(address, WAITERS)?;
                    }
                    Err(Error::GuardBlocked(address))
                }
                // A different value cannot match the futex comparison against
                // WAITERS. Do not park forever on malformed guest storage.
                _ => Err(Error::CxxGuard(format!(
                    "invalid guard state {state:#x} at {address:#x}"
                ))),
            }
        }
        "__cxa_guard_release" | "__cxa_guard_abort" => {
            let next = if name == "__cxa_guard_release" {
                COMPLETE
            } else {
                NOT_STARTED
            };
            // Bionic exchanges the low 32-bit state before attempting a waiter wake.
            engine.write_u32(address, next)?;
            if state == WAITERS {
                engine.scheduler.wake_all(Wait::Guard(address))?;
            }
            // These are void functions; no invented integer return value is needed.
            Ok(())
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    fn guard(engine: &mut Engine, state: u32) -> u64 {
        let address = engine.alloc_data(8, 8).unwrap();
        engine
            .write_u64(address, 0x89ab_cdef_0000_0000 | u64::from(state))
            .unwrap();
        address
    }
    fn invoke(engine: &mut Engine, name: &str, address: u64) -> Result<(), Error> {
        engine.uc.reg_write(RegisterARM64::X0, address).unwrap();
        call(engine, name)
    }
    fn state(engine: &Engine, address: u64) -> u32 {
        u32::from_le_bytes(engine.read(address, 4).unwrap().try_into().unwrap())
    }
    #[test]
    fn successful_initialization_is_observable_in_guest_memory_and_does_not_repeat() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, NOT_STARTED);
        invoke(&mut engine, "__cxa_guard_acquire", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 1);
        assert_eq!(state(&engine, address), UNDERWAY);
        assert_eq!(engine.read(address, 1).unwrap(), [0]);
        invoke(&mut engine, "__cxa_guard_release", address).unwrap();
        assert_eq!(engine.read_u64(address).unwrap(), 0x89ab_cdef_0000_0001);
        invoke(&mut engine, "__cxa_guard_acquire", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        // The guest state, not a host-side initialized set, is authoritative.
        engine.write_u32(address, NOT_STARTED).unwrap();
        invoke(&mut engine, "__cxa_guard_acquire", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 1);
    }
    #[test]
    fn aborted_initialization_can_retry_and_only_the_state_word_changes() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, NOT_STARTED);
        invoke(&mut engine, "__cxa_guard_acquire", address).unwrap();
        invoke(&mut engine, "__cxa_guard_abort", address).unwrap();
        assert_eq!(engine.read_u64(address).unwrap(), 0x89ab_cdef_0000_0000);
        invoke(&mut engine, "__cxa_guard_acquire", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 1);
        invoke(&mut engine, "__cxa_guard_release", address).unwrap();
        invoke(&mut engine, "__cxa_guard_abort", address).unwrap();
        assert_eq!(state(&engine, address), NOT_STARTED); // source exchanges unconditionally
    }
    #[test]
    fn abort_wakes_all_but_only_one_retry_wins_and_release_completes_the_rest() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, UNDERWAY);
        let gate = crate::scheduler::ResumeGate::default();
        let key = Wait::Guard(address);
        for tid in [2, 3] {
            engine
                .scheduler
                .enqueue(1, tid, engine.uc.context_init().unwrap())
                .unwrap();
        }
        // Two contenders wait while TID 3 is still initializing.
        for tid in [1, 2] {
            assert_eq!(engine.current_tid, tid);
            assert!(
                matches!(invoke(&mut engine, "__cxa_guard_acquire", address),
                Err(Error::GuardBlocked(p)) if p == address)
            );
            assert_eq!(engine.reg(0).unwrap(), address);
            assert_eq!(engine.read_u64(address).unwrap(), 0x89ab_cdef_0000_0200);
            gate.park(&mut engine, key, 0x1234).unwrap();
        }
        assert_eq!(engine.current_tid, 3);
        assert!(!engine.scheduler.has_ready());
        invoke(&mut engine, "__cxa_guard_abort", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), address);
        assert_eq!(state(&engine, address), NOT_STARTED);

        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 1);
        assert!(engine.scheduler.is_retry(key));
        call(&mut engine, "__cxa_guard_acquire").unwrap();
        assert!(!engine.scheduler.is_retry(key));
        assert_eq!(engine.reg(0).unwrap(), 1);
        assert_eq!(state(&engine, address), UNDERWAY);

        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 2);
        assert!(engine.scheduler.is_retry(key));
        assert!(matches!(call(&mut engine, "__cxa_guard_acquire"),
            Err(Error::GuardBlocked(p)) if p == address));
        assert!(!engine.scheduler.is_retry(key));
        assert_eq!(state(&engine, address), WAITERS);
        gate.park(&mut engine, key, 0x1234).unwrap();
        assert_eq!(engine.current_tid, 3);
        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 1);
        invoke(&mut engine, "__cxa_guard_release", address).unwrap();
        assert_eq!(engine.reg(0).unwrap(), address);
        assert_eq!(engine.read_u64(address).unwrap(), 0x89ab_cdef_0000_0001);
        gate.rotate(&mut engine).unwrap();
        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 2);
        assert!(engine.scheduler.is_retry(key));
        call(&mut engine, "__cxa_guard_acquire").unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        assert!(!engine.scheduler.is_retry(key));
        engine.cpu_clock.finish().unwrap();
    }

    #[test]
    fn publication_failure_does_not_wake_an_existing_waiter() {
        use unicorn_engine::{uc_error, unicorn_const::Prot};
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        engine.write_u32(page, UNDERWAY).unwrap();
        let gate = crate::scheduler::ResumeGate::default();
        engine
            .scheduler
            .enqueue(1, 2, engine.uc.context_init().unwrap())
            .unwrap();
        assert!(matches!(invoke(&mut engine, "__cxa_guard_acquire", page),
            Err(Error::GuardBlocked(p)) if p == page));
        gate.park(&mut engine, Wait::Guard(page), 0x1234).unwrap();
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ)
            .unwrap();
        for operation in ["__cxa_guard_abort", "__cxa_guard_release"] {
            assert!(matches!(
                invoke(&mut engine, operation, page),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
            assert!(!engine.scheduler.has_ready());
            assert_eq!(state(&engine, page), WAITERS);
        }
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        invoke(&mut engine, "__cxa_guard_release", page).unwrap();
        assert!(engine.scheduler.has_ready());
        engine.cpu_clock.finish().unwrap();
    }

    #[test]
    fn invalid_states_do_not_park_or_change_the_guard() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, NOT_STARTED);
        for prior in [2, 0x101, 0x300, u32::MAX] {
            engine.write_u32(address, prior).unwrap();
            assert!(matches!(
                invoke(&mut engine, "__cxa_guard_acquire", address),
                Err(Error::CxxGuard(_))
            ));
            assert_eq!(state(&engine, address), prior);
        }
    }
    #[test]
    fn invalid_addresses_and_alignment_fail_without_an_initialized_result() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, NOT_STARTED);
        for target in [0, 1, address + 4, 0x8000_0000, u64::MAX] {
            assert!(invoke(&mut engine, "__cxa_guard_acquire", target).is_err());
            assert_eq!(state(&engine, address), NOT_STARTED);
        }
    }
    #[test]
    fn native_guest_constructor_body_runs_once_across_onload_calls() {
        let mut engine = Engine::new().unwrap();
        let address = guard(&mut engine, NOT_STARTED);
        let counter = engine.alloc_data(8, 8).unwrap();
        let acquire = engine.import_stub("__cxa_guard_acquire").unwrap();
        let release = engine.import_stub("__cxa_guard_release").unwrap();
        for (register, value) in [
            (RegisterARM64::X19, address),
            (RegisterARM64::X20, counter),
            (RegisterARM64::X21, acquire),
            (RegisterARM64::X22, release),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        let words = [
            0xa9bf_7bfd,
            0xaa13_03e0,
            0xd63f_02a0,
            0x3400_00c0,
            0xb940_0280,
            0x1100_0400,
            0xb900_0280,
            0xaa13_03e0,
            0xd63f_02c0,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "guard-test.so".into(),
            base,
            size: words.len() as u64 * 4,
        };
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read(counter, 4).unwrap(), [1, 0, 0, 0]);
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read(counter, 4).unwrap(), [1, 0, 0, 0]);
        assert_eq!(engine.read_u64(address).unwrap(), 0x89ab_cdef_0000_0001);
    }
}
