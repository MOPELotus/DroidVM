//! Android 16 once-control transitions around an actual guest initializer call.
//! Source: bionic `android-16.0.0_r1/libc/bionic/pthread_once.cpp`.
//! Host phases run without guest preemption. Only the scheduler owns waiters.
use crate::{scheduler::Wait, Engine, Error};
use std::collections::HashMap;
const ENTER: &str = "[droidvm pthread_once enter]";
const COMPLETE: &str = "[droidvm pthread_once complete]";
#[derive(Debug, Default)]
pub(crate) struct Store {
    active: HashMap<u64, u32>,
}
pub(crate) fn handles(name: &str) -> bool {
    matches!(name, ENTER | COMPLETE)
}
pub(crate) fn build(engine: &mut Engine) -> Result<u64, Error> {
    // LLVM-assembled AArch64 shim: preserve LR/FP and control/routine on a 32-byte
    // stack frame; call enter, conditionally call the real routine, then complete.
    let words = [
        0xa9be_7bfd, // stp x29,x30,[sp,#-32]!
        0x9100_03fd, // mov x29,sp
        0xa901_07e0, // stp x0,x1,[sp,#16]
        0x5800_0170, // ldr x16, enter_pointer (+56)
        0xd63f_0200, // blr x16
        0x3400_00c0, // cbz w0, finished (+44)
        0xf940_0ff0, // ldr x16,[sp,#24] (init routine)
        0xd63f_0200, // blr x16
        0xf940_0be0, // ldr x0,[sp,#16] (control)
        0x5800_00f0, // ldr x16, complete_pointer (+64)
        0xd63f_0200, // blr x16
        0xa8c2_7bfd, // ldp x29,x30,[sp],#32
        0xd65f_03c0, // ret
        0xd503_201f, // alignment nop
        0,
        0,
        0,
        0, // two private handler pointers
        0xd420_0000,
        0xd65f_03c0, // enter trap + ret
        0xd420_0000,
        0xd65f_03c0, // complete trap + ret
    ];
    let base = engine.alloc_code(words.len() as u64 * 4, 8)?;
    for (index, word) in words.into_iter().enumerate() {
        engine.write_u32(base + index as u64 * 4, word)?;
    }
    engine.write_u64(base + 56, base + 72)?;
    engine.write_u64(base + 64, base + 80)?;
    engine.host_imports.insert(base + 72, ENTER.into());
    engine.host_imports.insert(base + 80, COMPLETE.into());
    Ok(base)
}
fn invalid(reason: &str) -> Error {
    Error::PthreadOnce(reason.into())
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if !handles(name) {
        return Err(Error::UnsupportedImport(name.into()));
    }
    let pointer = engine.reg(0)?;
    if pointer == 0 || pointer % 4 != 0 {
        return Err(invalid("control must be non-null and four-byte aligned"));
    }
    let state = u32::from_le_bytes(
        crate::libc_memory::read(engine, pointer, 4)?
            .try_into()
            .unwrap(),
    );
    if name == ENTER {
        // A wake never grants ownership. Replay ENTER with the same frame
        // and read the control word afresh, including after a spurious wake.
        let _ = engine.scheduler.take_retry(Wait::Once(pointer));
        if state == 2 {
            return engine.set_ret(0);
        }
        if state == 0 {
            if engine.once.active.contains_key(&pointer) {
                return Err(invalid("active control was reset during initialization"));
            }
            engine
                .once
                .active
                .try_reserve(1)
                .map_err(|_| Error::Allocation("once owner registry allocation failed".into()))?;
            crate::libc_memory::write(engine, pointer, &1_u32.to_le_bytes())?;
            engine.once.active.insert(pointer, engine.current_tid);
            return engine.set_ret(1);
        }
        // Bionic CAS sets any non-complete value to UNDERWAY. For an
        // unexpected old value, waiting on that old word would immediately
        // fail the futex comparison. With no guest interleaving, retry then
        // sees UNDERWAY and waits on 1, never running another initializer.
        engine.write_u32(pointer, 1)?;
        return Err(Error::OnceBlocked(pointer));
    }
    if state != 1 || engine.once.active.get(&pointer) != Some(&engine.current_tid) {
        return Err(invalid("completion without the running initializer owner"));
    }
    // The guest routine actually returned to the shim before this host phase.
    crate::libc_memory::write(engine, pointer, &2_u32.to_le_bytes())?;
    engine.once.active.remove(&pointer);
    engine.scheduler.wake_all(Wait::Once(pointer))?;
    engine.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    fn control(engine: &mut Engine, state: u32) -> u64 {
        let pointer = engine.alloc_data(8, 8).unwrap();
        engine
            .write_u64(pointer, 0x89ab_cdef_0000_0000 | u64::from(state))
            .unwrap();
        pointer
    }
    fn phase(engine: &mut Engine, name: &str, pointer: u64) -> Result<(), Error> {
        engine.set_ret(pointer).unwrap();
        call(engine, name)
    }
    fn counter(engine: &mut Engine) -> (u64, u64) {
        let pointer = engine.alloc_data(4, 4).unwrap();
        engine.write_u32(pointer, 0).unwrap();
        let words = [
            0x5800_00c2,
            0xb940_0043,
            0x1100_0463,
            0xb900_0043,
            0x5280_00e0,
            0xd65f_03c0,
            0,
            0,
        ];
        let routine = engine.alloc_code(32, 8).unwrap();
        for (i, word) in words.into_iter().enumerate() {
            engine.write_u32(routine + i as u64 * 4, word).unwrap();
        }
        engine.write_u64(routine + 24, pointer).unwrap();
        (pointer, routine)
    }
    fn module(engine: &mut Engine, pointer: u64, routine: u64, twice: bool) -> Module {
        let once = engine.import_stub("pthread_once").unwrap();
        engine.uc.reg_write(RegisterARM64::X20, pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X21, routine).unwrap();
        engine.uc.reg_write(RegisterARM64::X22, once).unwrap();
        let mut words = vec![
            0xa9bf_7bfd,
            0xaa14_03e0,
            0xaa15_03e1,
            0xd63f_02c0,
            0xaa00_03f3,
        ];
        if twice {
            words.extend([0xaa14_03e0, 0xaa1f_03e1, 0xd63f_02c0, 0xaa00_03f7]);
        }
        words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        Module {
            name: "once.so".into(),
            base,
            size: words.len() as u64 * 4,
        }
    }
    fn nested_routine(engine: &mut Engine, inner: u64, initialize: u64, count: u64) -> u64 {
        let once = engine.import_stub("pthread_once").unwrap();
        for (reg, value) in [
            (RegisterARM64::X24, inner),
            (RegisterARM64::X25, initialize),
            (RegisterARM64::X26, once),
            (RegisterARM64::X27, count),
        ] {
            engine.uc.reg_write(reg, value).unwrap();
        }
        engine
            .words_stub(&[
                0xa9bf_7bfd,
                0xaa18_03e0,
                0xaa19_03e1,
                0xd63f_0340,
                0xb940_0362,
                0x1100_0442,
                0xb900_0362,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap()
    }
    #[test]
    fn real_initializer_runs_once_across_calls_and_onloads_and_its_return_bits_are_ignored() {
        let mut engine = Engine::new().unwrap();
        let pointer = control(&mut engine, 0);
        let (count, routine) = counter(&mut engine);
        let program = module(&mut engine, pointer, routine, true);
        let stack = engine.uc.reg_read(RegisterARM64::SP).unwrap();
        for _ in 0..2 {
            engine.run_onload(&program).unwrap();
            assert_eq!(engine.read(count, 4).unwrap(), 1_u32.to_le_bytes());
            assert_eq!(engine.uc.reg_read(RegisterARM64::X19).unwrap(), 0);
            assert_eq!(engine.uc.reg_read(RegisterARM64::X23).unwrap(), 0);
            assert_eq!(engine.uc.reg_read(RegisterARM64::SP).unwrap(), stack);
        }
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0002);
        assert!(engine.once.active.is_empty());
    }
    #[test]
    fn nested_distinct_controls_execute_both_real_callbacks_without_corrupting_the_stack() {
        let mut engine = Engine::new().unwrap();
        let outer = control(&mut engine, 0);
        let inner = control(&mut engine, 0);
        let (inner_count, inner_routine) = counter(&mut engine);
        let (outer_count, _) = counter(&mut engine);
        let routine = nested_routine(&mut engine, inner, inner_routine, outer_count);
        let program = module(&mut engine, outer, routine, true);
        engine.run_onload(&program).unwrap();
        assert_eq!(engine.read(inner_count, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(engine.read(outer_count, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(engine.read_u64(outer).unwrap(), 0x89ab_cdef_0000_0002);
        assert_eq!(engine.read_u64(inner).unwrap(), 0x89ab_cdef_0000_0002);
        assert!(engine.once.active.is_empty());
    }
    #[test]
    fn callback_abort_does_not_publish_completion_or_fake_a_successful_return() {
        let mut engine = Engine::new().unwrap();
        let pointer = control(&mut engine, 0);
        let abort = engine.import_stub("abort").unwrap();
        let program = module(&mut engine, pointer, abort, false);
        assert!(
            matches!(engine.run_onload(&program),Err(Error::GuestAbort(name)) if name=="abort")
        );
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0001);
        assert_eq!(engine.once.active.get(&pointer), Some(&engine.current_tid));
    }
    #[test]
    fn recursive_once_waits_instead_of_rerunning_or_marking_the_initializer_complete() {
        let mut engine = Engine::new().unwrap();
        let pointer = control(&mut engine, 0);
        let (count, _) = counter(&mut engine);
        let routine = nested_routine(&mut engine, pointer, 0, count);
        engine.uc.reg_write(RegisterARM64::X25, routine).unwrap();
        let program = module(&mut engine, pointer, routine, false);
        assert!(matches!(engine.run_onload(&program),Err(Error::OnceBlocked(p)) if p==pointer));
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0001);
        assert_eq!(engine.read(count, 4).unwrap(), 0_u32.to_le_bytes());
        assert_eq!(engine.once.active[&pointer], engine.current_tid);
    }
    #[test]
    fn completion_requires_owner_and_replayed_enter_observes_published_state() {
        let mut engine = Engine::new().unwrap();
        let pointer = control(&mut engine, 0);
        phase(&mut engine, ENTER, pointer).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 1);
        engine.current_tid = 2;
        // A competing caller cannot claim ownership, even if it retries.
        for _ in 0..2 {
            assert!(matches!(
                phase(&mut engine, ENTER, pointer),
                Err(Error::OnceBlocked(p)) if p == pointer
            ));
            assert_eq!(engine.reg(0).unwrap(), pointer);
            assert_eq!(engine.once.active[&pointer], 1);
        }
        assert!(matches!(
            phase(&mut engine, COMPLETE, pointer),
            Err(Error::PthreadOnce(_))
        ));
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0001);
        engine.current_tid = 1;
        phase(&mut engine, COMPLETE, pointer).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0002);
        assert!(!engine.once.active.contains_key(&pointer));
        engine.current_tid = 2;
        phase(&mut engine, ENTER, pointer).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        assert!(engine.once.active.is_empty());
    }
    #[test]
    fn unexpected_control_retries_as_underway_without_granting_ownership() {
        let mut engine = Engine::new().unwrap();
        let pointer = control(&mut engine, 9);
        assert!(
            matches!(phase(&mut engine, ENTER, pointer), Err(Error::OnceBlocked(p)) if p==pointer)
        );
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x89ab_cdef_0000_0001);
        assert!(engine.once.active.is_empty());
        assert!(matches!(
            phase(&mut engine, COMPLETE, pointer),
            Err(Error::PthreadOnce(_))
        ));
    }
    #[test]
    fn completion_store_failure_does_not_discard_initializer_owner() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        phase(&mut engine, ENTER, page).unwrap();
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ)
            .unwrap();
        assert!(matches!(
            phase(&mut engine, COMPLETE, page),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(engine.once.active[&page], engine.current_tid);
        assert_eq!(engine.read(page, 4).unwrap(), 1_u32.to_le_bytes());
    }
    #[test]
    fn completed_readonly_controls_skip_the_callback_and_private_phases_are_not_imported_abis() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
        engine.uc.mem_write(page, &2_u32.to_le_bytes()).unwrap();
        let program = module(&mut engine, page, 0, true);
        engine.run_onload(&program).unwrap();
        assert_eq!(engine.uc.reg_read(RegisterARM64::X19).unwrap(), 0);
        engine.uc.mem_write(page, &0_u32.to_le_bytes()).unwrap();
        assert!(matches!(
            phase(&mut engine, ENTER, page),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert!(engine.once.active.is_empty());
        for pointer in [0, 17] {
            assert!(matches!(
                phase(&mut engine, ENTER, pointer),
                Err(Error::PthreadOnce(_))
            ));
        }
        for name in [ENTER, COMPLETE] {
            let address = engine.import_stub(name).unwrap();
            assert_eq!(engine.unsupported_imports[&address], name);
        }
    }
}
