//! Android 16 pthread keys: process-wide slots and native `bionic_tls` generation-tagged values.
//! Exit cleanup yields one guest destructor at a time so callbacks can mutate the keys.
use crate::{Engine, Error};
const COUNT: usize = 130; // PTHREAD_KEYS_MAX(128) + libc/jemalloc extra capacity(2).
const VALID: u32 = 1 << 31;
const DESTRUCTOR_ITERATIONS: usize = 4; // Android 16 PTHREAD_DESTRUCTOR_ITERATIONS
#[derive(Debug)]
pub(crate) struct Store {
    // (sequence, destructor); odd sequences are allocated. Callback is retained, never run eagerly.
    slots: [(u64, u64); COUNT],
}
impl Default for Store {
    fn default() -> Self {
        Self {
            slots: [(0, 0); COUNT],
        }
    }
}

/// One suspended bionic `pthread_key_clean_all` scan per exiting thread.
#[derive(Default)]
pub(crate) struct Cleanup {
    owner: Option<u32>,
    completed_rounds: usize,
    cursor: usize,
}
impl Cleanup {
    /// Clear the value before yielding (destructor, argument). Resume only after
    /// that guest callback returns, with the exiting thread's TLS restored.
    pub(crate) fn next(&mut self, e: &mut Engine) -> Result<Option<(u64, u64)>, Error> {
        while self.completed_rounds < DESTRUCTOR_ITERATIONS {
            if *self.owner.get_or_insert(e.current_tid) != e.current_tid {
                return Err(Error::Scheduler(
                    "TSD cleanup resumed on a different thread".into(),
                ));
            }
            for index in self.cursor..COUNT {
                let sequence = e.tsd.slots[index].0;
                if sequence & 1 == 0 {
                    continue;
                }
                let slot = crate::tls::key_data(e, index)?;
                if e.read_u64(slot)? != sequence {
                    continue;
                }
                let argument = e.read_u64(slot + 8)?;
                if argument == 0 {
                    continue;
                }
                // Re-read the live generation after resolving the destructor.
                // Slots without a destructor stay visible to other callbacks.
                let destructor = e.tsd.slots[index].1;
                if destructor == 0 || e.tsd.slots[index].0 != sequence {
                    continue;
                }
                e.write_u64(slot + 8, 0)?;
                self.cursor = index + 1;
                return Ok(Some((destructor, argument)));
            }
            // The cursor advances only when a callback was yielded this round.
            if self.cursor == 0 {
                self.completed_rounds = DESTRUCTOR_ITERATIONS;
                break;
            }
            self.completed_rounds += 1;
            self.cursor = 0;
        }
        Ok(None)
    }
}

pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "pthread_key_create" | "pthread_key_delete" | "pthread_getspecific" | "pthread_setspecific"
    )
}
fn decode(key: u32) -> Option<usize> {
    let index = (key & !VALID) as usize;
    (key & VALID != 0 && index < COUNT).then_some(index)
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if name == "pthread_key_create" {
        let pointer = engine.reg(0)?;
        let destructor = engine.reg(1)?;
        let Some(index) = engine
            .tsd
            .slots
            .iter()
            .position(|&(sequence, _)| sequence & 1 == 0)
        else {
            return engine.set_ret(11);
        };
        let sequence = engine.tsd.slots[index].0.wrapping_add(1);
        let key = (index as u32) | VALID;
        // Validate and write exactly a pthread_key_t, with no publication after a bad guest store.
        crate::libc_memory::write(engine, pointer, &key.to_le_bytes())?;
        engine.tsd.slots[index] = (sequence, destructor);
        return engine.set_ret(0);
    }
    if !supports(name) {
        return Err(Error::UnsupportedImport(name.into()));
    }
    let Some(index) = decode(engine.reg(0)? as u32) else {
        return engine.set_ret(if name == "pthread_getspecific" { 0 } else { 22 });
    };
    let sequence = engine.tsd.slots[index].0;
    let allocated = sequence & 1 != 0;
    match name {
        "pthread_key_delete" => {
            if !allocated {
                return engine.set_ret(22);
            }
            // Invalidate all threads by changing generation; never call the destructor on delete.
            engine.tsd.slots[index].0 = sequence.wrapping_add(1);
            engine.set_ret(0)
        }
        "pthread_getspecific" => {
            let address = crate::tls::key_data(engine, index)?;
            if allocated {
                let generation = u64::from_le_bytes(
                    crate::libc_memory::read(engine, address, 8)?
                        .try_into()
                        .unwrap(),
                );
                if generation == sequence {
                    let value = u64::from_le_bytes(
                        crate::libc_memory::read(engine, address + 8, 8)?
                            .try_into()
                            .unwrap(),
                    );
                    return engine.set_ret(value);
                }
            }
            // Bionic clears only data on stale reads, retaining the old per-thread seq.
            crate::libc_memory::write(engine, address + 8, &0_u64.to_le_bytes())?;
            engine.set_ret(0)
        }
        "pthread_setspecific" => {
            if !allocated {
                return engine.set_ret(22);
            }
            let value = engine.reg(1)?;
            let address = crate::tls::key_data(engine, index)?;
            crate::libc_memory::write(engine, address, &sequence.to_le_bytes())?;
            crate::libc_memory::write(engine, address + 8, &value.to_le_bytes())?;
            engine.set_ret(0)
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    fn invoke(engine: &mut Engine, name: &str, first: u64, second: u64) -> Result<u64, Error> {
        engine.uc.reg_write(RegisterARM64::X0, first).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, second).unwrap();
        call(engine, name)?;
        engine.reg(0)
    }
    fn create(engine: &mut Engine, destructor: u64) -> u32 {
        let pointer = engine.alloc_data(4, 4).unwrap();
        assert_eq!(
            invoke(engine, "pthread_key_create", pointer, destructor).unwrap(),
            0
        );
        u32::from_le_bytes(engine.read(pointer, 4).unwrap().try_into().unwrap())
    }
    fn set(engine: &mut Engine, key: u64, value: u64) {
        assert_eq!(
            invoke(engine, "pthread_setspecific", key, value).unwrap(),
            0
        );
    }
    #[test]
    fn cleanup_clears_before_each_callback_and_stops_after_four_rounds() {
        let mut engine = Engine::new().unwrap();
        let key = u64::from(create(&mut engine, 0x1000));
        let retained = u64::from(create(&mut engine, 0));
        let slot = crate::tls::key_data(&engine, 0).unwrap();
        set(&mut engine, key, 1);
        set(&mut engine, retained, u64::MAX);
        let mut cleanup = Cleanup::default();
        for argument in 1..=4 {
            assert_eq!(cleanup.next(&mut engine).unwrap(), Some((0x1000, argument)));
            assert_eq!(engine.read_u64(slot).unwrap(), 1);
            assert_eq!(
                invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
                0
            );
            assert_eq!(
                invoke(&mut engine, "pthread_getspecific", retained, 0).unwrap(),
                u64::MAX
            );
            set(&mut engine, key, argument + 1);
        }
        assert_eq!(cleanup.next(&mut engine).unwrap(), None);
        assert_eq!(engine.read_u64(slot + 8).unwrap(), 5);
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", retained, 0).unwrap(),
            u64::MAX
        );
    }
    #[test]
    fn cleanup_observes_live_later_slots_and_defers_revisiting_earlier_slots() {
        let mut engine = Engine::new().unwrap();
        let first = u64::from(create(&mut engine, 0x1000));
        let stale = create(&mut engine, 0x2000);
        let replaced = create(&mut engine, 0x3000);
        let stale_slot = crate::tls::key_data(&engine, 1).unwrap();
        set(&mut engine, first, 1);
        set(&mut engine, u64::from(stale), 2);
        set(&mut engine, u64::from(replaced), 3);
        let mut cleanup = Cleanup::default();
        assert_eq!(cleanup.next(&mut engine).unwrap(), Some((0x1000, 1)));
        // Simulate the first callback replacing both later keys, but only
        // installing a new value for the second replacement.
        for (key, destructor) in [(stale, 0x4000), (replaced, 0x5000)] {
            assert_eq!(
                invoke(&mut engine, "pthread_key_delete", u64::from(key), 0).unwrap(),
                0
            );
            assert_eq!(create(&mut engine, destructor), key);
        }
        set(&mut engine, first, 4);
        set(&mut engine, u64::from(replaced), 5);
        assert_eq!(cleanup.next(&mut engine).unwrap(), Some((0x5000, 5)));
        assert_eq!(cleanup.next(&mut engine).unwrap(), Some((0x1000, 4)));
        assert_eq!(cleanup.next(&mut engine).unwrap(), None);
        assert_eq!(engine.read_u64(stale_slot).unwrap(), 1);
        assert_eq!(engine.read_u64(stale_slot + 8).unwrap(), 2);
    }
    #[test]
    fn cleanup_with_no_callbacks_finishes_permanently_after_an_empty_round() {
        let mut engine = Engine::new().unwrap();
        let key = u64::from(create(&mut engine, 0x1000));
        set(&mut engine, key, 0);
        let mut cleanup = Cleanup::default();
        assert_eq!(cleanup.next(&mut engine).unwrap(), None);
        set(&mut engine, key, 42);
        assert_eq!(cleanup.next(&mut engine).unwrap(), None);
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            42
        );
    }
    #[test]
    fn cleanup_never_yields_on_a_failed_clear_or_resumes_on_a_different_thread() {
        let mut engine = Engine::new().unwrap();
        let key = u64::from(create(&mut engine, 0x1000));
        set(&mut engine, key, 1);
        let slot = crate::tls::key_data(&engine, 0).unwrap();
        let page = slot & !(crate::PAGE - 1);
        let mut cleanup = Cleanup::default();
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ)
            .unwrap();
        assert!(matches!(
            cleanup.next(&mut engine),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(engine.read_u64(slot + 8).unwrap(), 1);
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        assert_eq!(cleanup.next(&mut engine).unwrap(), Some((0x1000, 1)));
        crate::tls::install_test_context(&mut engine, 2);
        set(&mut engine, key, 2);
        assert!(matches!(
            cleanup.next(&mut engine),
            Err(Error::Scheduler(_))
        ));
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            2
        );
    }
    #[test]
    fn create_writes_signed_32_bit_key_and_retains_callback_without_eager_execution() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(24, 8).unwrap();
        engine.write(pointer, &[0xcc; 24]).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_key_create", pointer + 3, 0x1234_5678).unwrap(),
            0
        );
        let bytes = engine.read(pointer, 24).unwrap();
        assert_eq!(&bytes[..3], &[0xcc; 3]);
        assert_eq!(&bytes[3..7], &VALID.to_le_bytes());
        assert_eq!(&bytes[7..], &[0xcc; 17]);
        assert_eq!(engine.tsd.slots[0], (1, 0x1234_5678));
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", u64::from(VALID), 0).unwrap(),
            0
        );
        assert_eq!(
            engine
                .read(crate::tls::key_data(&engine, 0).unwrap(), 16)
                .unwrap(),
            [0; 16]
        );
    }
    #[test]
    fn values_follow_native_tls_across_contexts_including_null_reset() {
        let mut engine = Engine::new().unwrap();
        let key = u64::from(create(&mut engine, 0));
        invoke(&mut engine, "pthread_setspecific", key, u64::MAX).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            u64::MAX
        );
        let (_, second_tp) = crate::tls::install_test_context(&mut engine, 2);
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0
        );
        invoke(&mut engine, "pthread_setspecific", key, 0x1234).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0x1234
        );
        engine
            .uc
            .reg_write(RegisterARM64::TPIDR_EL0, crate::TLS_BASE)
            .unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            u64::MAX
        );
        invoke(&mut engine, "pthread_setspecific", key, 0).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0
        );
        engine
            .uc
            .reg_write(RegisterARM64::TPIDR_EL0, second_tp)
            .unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0x1234
        );
        // These are native TLS identity fixtures; no guest thread was created or scheduled.
    }
    #[test]
    fn delete_and_recreate_invalidate_all_old_values_without_calling_the_destructor() {
        let mut engine = Engine::new().unwrap();
        let key = create(&mut engine, 0x1234);
        let raw = u64::from(key);
        invoke(&mut engine, "pthread_setspecific", raw, 11).unwrap();
        let first_slot = crate::tls::key_data(&engine, 0).unwrap();
        let (_, second_tp) = crate::tls::install_test_context(&mut engine, 2);
        let second_slot = crate::tls::key_data(&engine, 0).unwrap();
        invoke(&mut engine, "pthread_setspecific", raw, 22).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_key_delete", raw, 0).unwrap(),
            0
        );
        assert_eq!(engine.tsd.slots[0], (2, 0x1234));
        assert_eq!(engine.read_u64(first_slot + 8).unwrap(), 11);
        assert_eq!(engine.read_u64(second_slot + 8).unwrap(), 22);
        assert_eq!(
            invoke(&mut engine, "pthread_key_delete", raw, 0).unwrap(),
            22
        );
        assert_eq!(create(&mut engine, 0x5678), key);
        assert_eq!(engine.tsd.slots[0], (3, 0x5678));
        for tp in [crate::TLS_BASE, second_tp] {
            engine.uc.reg_write(RegisterARM64::TPIDR_EL0, tp).unwrap();
            assert_eq!(
                invoke(&mut engine, "pthread_getspecific", raw, 0).unwrap(),
                0
            );
        }
        for slot in [first_slot, second_slot] {
            assert_eq!(engine.read_u64(slot).unwrap(), 1);
            assert_eq!(engine.read_u64(slot + 8).unwrap(), 0);
        }
        invoke(&mut engine, "pthread_setspecific", raw, 33).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", raw, 0).unwrap(),
            33
        );
    }
    #[test]
    fn invalid_key_status_and_pool_exhaustion_preserve_errno_and_output_storage() {
        let mut engine = Engine::new().unwrap();
        crate::clocks::set_errno(&mut engine, 77).unwrap();
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        for key in [0, 1, 129, u64::from(VALID + COUNT as u32), u64::MAX] {
            assert_eq!(
                invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
                0
            );
            assert_eq!(
                invoke(&mut engine, "pthread_setspecific", key, 1).unwrap(),
                22
            );
            assert_eq!(
                invoke(&mut engine, "pthread_key_delete", key, 0).unwrap(),
                22
            );
        }
        let pointer = engine.alloc_data(8, 8).unwrap();
        engine.write(pointer, &[0xcc; 8]).unwrap();
        for i in 0..COUNT {
            assert_eq!(create(&mut engine, i as u64), VALID | i as u32);
        }
        assert_eq!(
            invoke(&mut engine, "pthread_key_create", pointer, 0).unwrap(),
            11
        );
        assert_eq!(engine.read(pointer, 8).unwrap(), [0xcc; 8]);
        assert_eq!(invoke(&mut engine, "pthread_key_create", 0, 0).unwrap(), 11);
        assert_eq!(
            invoke(&mut engine, "pthread_key_delete", u64::from(VALID | 64), 0).unwrap(),
            0
        );
        assert_eq!(create(&mut engine, 99), VALID | 64);
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }
    #[test]
    fn bad_key_output_does_not_publish_a_slot_and_key_arguments_use_only_the_low_word() {
        let mut engine = Engine::new().unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_key_create", 0, 0),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
        let page = 0x7900_0000;
        engine.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_key_create", page, 0),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(engine.tsd.slots[0], (0, 0));
        let key = create(&mut engine, 0);
        assert_eq!(key, VALID);
        let sign_extended = i64::from(key as i32) as u64;
        invoke(&mut engine, "pthread_setspecific", sign_extended, 0x1234).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", u64::from(key), 0).unwrap(),
            0x1234
        );
    }
    #[test]
    fn native_key_bytes_are_authoritative_and_stale_reads_only_clear_data() {
        let mut engine = Engine::new().unwrap();
        let key = u64::from(create(&mut engine, 0));
        let slot = crate::tls::key_data(&engine, 0).unwrap();
        invoke(&mut engine, "pthread_setspecific", key, 0).unwrap();
        assert_eq!(engine.read_u64(slot).unwrap(), 1);
        assert_eq!(engine.read_u64(slot + 8).unwrap(), 0);
        engine.write_u64(slot + 8, 0x1234).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0x1234
        );
        // A mismatched native generation is visible even if no host API stored it.
        engine.write_u64(slot, 7).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            0
        );
        assert_eq!(engine.read_u64(slot).unwrap(), 7);
        assert_eq!(engine.read_u64(slot + 8).unwrap(), 0);
        invoke(&mut engine, "pthread_setspecific", key, 99).unwrap();
        engine
            .uc
            .mem_protect(slot & !(crate::PAGE - 1), crate::PAGE, Prot::READ)
            .unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_getspecific", key, 0).unwrap(),
            99
        );
        invoke(&mut engine, "pthread_key_delete", key, 0).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_getspecific", key, 0),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(engine.read_u64(slot).unwrap(), 1);
        assert_eq!(engine.read_u64(slot + 8).unwrap(), 99);
    }
    #[test]
    fn last_native_key_keeps_adjacent_locale_and_bad_tls_cannot_become_host_state() {
        let mut engine = Engine::new().unwrap();
        let mut key = 0;
        for _ in 0..COUNT {
            key = u64::from(create(&mut engine, 0));
        }
        let native = crate::tls::key_data(&engine, 0).unwrap();
        engine.write_u64(native + 2080, 0xfeed).unwrap();
        invoke(&mut engine, "pthread_setspecific", key, u64::MAX).unwrap();
        assert_eq!(engine.read_u64(native + 129 * 16).unwrap(), 1);
        assert_eq!(engine.read_u64(native + 129 * 16 + 8).unwrap(), u64::MAX);
        assert_eq!(engine.read_u64(native + 2080).unwrap(), 0xfeed);
        engine.write_u64(crate::TLS_BASE - 8, 0).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_setspecific", key, 44),
            Err(Error::Allocation(_))
        ));
        assert_eq!(
            invoke(&mut engine, "pthread_setspecific", 0, 44).unwrap(),
            22
        );
        engine.write_u64(crate::TLS_BASE - 8, u64::MAX - 7).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_getspecific", u64::from(VALID), 0),
            Err(Error::Allocation(_))
        ));
        engine.write_u64(crate::TLS_BASE - 8, 0x1000).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_getspecific", u64::from(VALID), 0),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    #[test]
    fn real_arm64_key_create_get_set_uses_the_process_key_and_exact_pointer_value() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(8, 8).unwrap();
        engine.write(pointer, &[0xcc; 8]).unwrap();
        for (register, name) in [
            (RegisterARM64::X20, "pthread_key_create"),
            (RegisterARM64::X21, "pthread_setspecific"),
            (RegisterARM64::X22, "pthread_getspecific"),
        ] {
            let function = engine.import_stub(name).unwrap();
            engine.uc.reg_write(register, function).unwrap();
        }
        engine.uc.reg_write(RegisterARM64::X23, pointer).unwrap();
        engine
            .uc
            .reg_write(RegisterARM64::X24, 0xdead_beef_dead_beef)
            .unwrap();
        let words = [
            0xa9bf_7bfd,
            0xaa17_03e0,
            0xaa1f_03e1,
            0xd63f_0280,
            0xaa00_03fa,
            0xb940_02e0,
            0x2a00_03f9,
            0xd63f_02c0,
            0xaa00_03fb,
            0x2a19_03e0,
            0xaa18_03e1,
            0xd63f_02a0,
            0xaa00_03fc,
            0x2a19_03e0,
            0xd63f_02c0,
            0xaa00_03f3,
            0xd53b_d048, // mrs x8,tpidr_el0
            0xf85f_8108, // ldur x8,[x8,#-8]: native bionic_tls
            0xa940_2909, // ldp x9,x10,[x8]: actual key seq/data
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "tsd.so".into(),
                base,
                size: 92,
            })
            .unwrap();
        assert_eq!(engine.uc.reg_read(RegisterARM64::X26).unwrap(), 0);
        assert_eq!(engine.uc.reg_read(RegisterARM64::X27).unwrap(), 0);
        assert_eq!(engine.uc.reg_read(RegisterARM64::X28).unwrap(), 0);
        assert_eq!(engine.uc.reg_read(RegisterARM64::X9).unwrap(), 1);
        assert_eq!(
            engine.uc.reg_read(RegisterARM64::X10).unwrap(),
            0xdead_beef_dead_beef
        );
        assert_eq!(
            engine.uc.reg_read(RegisterARM64::X19).unwrap(),
            0xdead_beef_dead_beef
        );
        assert_eq!(engine.read(pointer + 4, 4).unwrap(), [0xcc; 4]);
    }
}
