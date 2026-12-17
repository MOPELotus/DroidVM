//! Android 16 LP64 condition-variable waits in one guest process.
//! Reference: bionic `android-16.0.0_r1/libc/bionic/pthread_cond.cpp`.
use crate::{
    cond_deadline::{self, Prepared},
    scheduler::Wait,
    threading, Engine, Error,
};

const COUNTER_STEP: u32 = 4;

pub fn supports(name: &str) -> bool {
    matches!(
        name,
        "pthread_cond_init"
            | "pthread_cond_destroy"
            | "pthread_cond_wait"
            | "pthread_cond_timedwait"
            | "pthread_cond_timedwait_monotonic_np"
            | "pthread_cond_clockwait"
            | "pthread_cond_signal"
            | "pthread_cond_broadcast"
            | "pthread_condattr_init"
            | "pthread_condattr_destroy"
            | "pthread_condattr_getclock"
            | "pthread_condattr_setclock"
            | "pthread_condattr_getpshared"
            | "pthread_condattr_setpshared"
    )
}

fn word(engine: &Engine, address: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        engine.read(address, 4)?.try_into().unwrap(),
    ))
}

fn waiter_address(cond: u64) -> Result<u64, Error> {
    cond.checked_add(4)
        .ok_or_else(|| Error::Allocation("condition waiter address overflow".into()))
}

fn pulse(engine: &mut Engine, cond: u64, all: bool) -> Result<(), Error> {
    // LP64 leaves even the sequence word untouched when nobody is waiting.
    if word(engine, waiter_address(cond)?)? == 0 {
        return Ok(());
    }
    // Settle due waits first. Dequeuing a signalled waiter cancels its
    // deadline immediately, even if it cannot reacquire its mutex yet.
    engine.scheduler.poll_timers()?;
    let next = word(engine, cond)?.wrapping_add(COUNTER_STEP);
    engine.write_u32(cond, next)?;
    if all {
        engine.scheduler.wake_all(Wait::Cond(cond))
    } else {
        engine.scheduler.wake_one(Wait::Cond(cond))
    }
}

// Bionic ignores both mutex integer results. An emulator failure or a blocked
// reacquisition must still propagate. Keep X0/X1 intact for same-PC replay.
fn mutex_call(engine: &mut Engine, cond: u64, mutex: u64, operation: &str) -> Result<(), Error> {
    engine.set_ret(mutex)?;
    let result = threading::call(engine, operation);
    engine.set_ret(cond)?;
    result
}

fn wait(engine: &mut Engine, name: &str, cond: u64, mutex: u64) -> Result<u64, Error> {
    if !engine.scheduler.is_retry(Wait::Mutex(mutex)) {
        if !engine.scheduler.take_retry(Wait::Cond(cond)) {
            let deadline = match cond_deadline::prepare(engine, name, cond)? {
                Prepared::Return(code) => return Ok(code),
                Prepared::Wait(deadline) => deadline,
            };
            if cond % 4 != 0 {
                return Err(Error::Scheduler(format!(
                    "unaligned condition futex at {cond:#x}"
                )));
            }
            let expected = word(engine, cond)?;
            let count = waiter_address(cond)?;
            let registered = word(engine, count)?.wrapping_add(1);
            // Validate the frozen snapshot before registering the waiter
            // or releasing its mutex. No guest code runs until the wait.
            let timer = deadline.for_scheduler(engine)?;
            engine.write_u32(count, registered)?;
            mutex_call(engine, cond, mutex, "pthread_mutex_unlock")?;
            // Release, comparison and park occur without a guest context switch.
            // A changed sequence is the immediate EAGAIN path of FUTEX_WAIT.
            // A negative converted realtime deadline times out in Bionic
            // before it even enters the kernel to compare the futex.
            if timer.as_ref().is_some_and(|value| value.before_boot)
                || word(engine, cond)? == expected
            {
                if let Some(timer) = timer {
                    timer.arm(engine)?;
                }
                return Err(Error::CondBlocked(cond));
            }
        }
        // Count a woken waiter until it actually returns from FUTEX_WAIT,
        // then leave the count before trying to acquire the mutex again.
        let count = waiter_address(cond)?;
        let remaining = word(engine, count)?.wrapping_sub(1);
        engine.write_u32(count, remaining)?;
    }
    // On subsequent retries only pthread_mutex_lock consumes the Mutex mark.
    mutex_call(engine, cond, mutex, "pthread_mutex_lock")?;
    Ok(
        if engine
            .scheduler
            .take_timeout(engine.current_tid, Wait::Cond(cond))
        {
            cond_deadline::ETIMEDOUT
        } else {
            0
        },
    )
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let pointer = engine.reg(0)?;
    let argument = engine.reg(1)?;
    let result = match name {
        "pthread_cond_init" => {
            let flags = if argument == 0 {
                0
            } else {
                engine.read_u64(argument)? & 3
            };
            // LP64 pthread_cond_t is 48 bytes; Bionic writes only state/waiters.
            engine.write_u32(pointer, flags as u32)?;
            engine.write_u32(waiter_address(pointer)?, 0)?;
            0
        }
        "pthread_cond_destroy" => {
            engine.write_u32(pointer, 0xdead_c04d)?;
            0
        }
        "pthread_cond_wait"
        | "pthread_cond_timedwait"
        | "pthread_cond_timedwait_monotonic_np"
        | "pthread_cond_clockwait" => wait(engine, name, pointer, argument)?,
        "pthread_cond_signal" | "pthread_cond_broadcast" => {
            pulse(engine, pointer, name == "pthread_cond_broadcast")?;
            0
        }
        "pthread_condattr_init" => {
            engine.write_u64(pointer, 0)?;
            0
        }
        "pthread_condattr_destroy" => {
            engine.write_u64(pointer, 0xdead_a11d)?;
            0
        }
        "pthread_condattr_getclock" | "pthread_condattr_getpshared" => {
            let flags = engine.read_u64(pointer)?;
            let value = if name.ends_with("getclock") {
                (flags & 2) >> 1
            } else {
                flags & 1
            };
            engine.write_u32(argument, value as u32)?;
            0
        }
        "pthread_condattr_setclock" | "pthread_condattr_setpshared" => {
            let value = argument as u32;
            if value > 1 {
                22
            } else {
                let flags = engine.read_u64(pointer)?;
                let shift = u32::from(name.ends_with("setclock"));
                // Preserve the OR behavior of the pinned Bionic implementation.
                engine.write_u64(pointer, flags | (u64::from(value) << shift))?;
                0
            }
        }
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    engine.set_ret(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};

    fn invoke(engine: &mut Engine, name: &str, pointer: u64, argument: u64) -> Result<u64, Error> {
        engine.set_ret(pointer)?;
        engine.uc.reg_write(RegisterARM64::X1, argument)?;
        call(engine, name)?;
        engine.reg(0)
    }

    #[test]
    fn init_destroy_and_empty_broadcast_preserve_reserved_storage() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(56, 8).unwrap();
        engine.write(pointer, &[0xaa; 56]).unwrap();
        engine.write_u64(pointer + 48, 3).unwrap();
        invoke(&mut engine, "pthread_cond_init", pointer, pointer + 48).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 3);
        assert_eq!(engine.read(pointer + 8, 40).unwrap(), [0xaa; 40]);
        for name in ["pthread_cond_broadcast", "pthread_cond_signal"] {
            assert_eq!(invoke(&mut engine, name, pointer, 0).unwrap(), 0);
            assert_eq!(engine.read_u64(pointer).unwrap(), 3);
        }
        invoke(&mut engine, "pthread_cond_destroy", pointer, 0).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0xdead_c04d);
    }

    #[test]
    fn nonempty_pulses_wrap_sequence_but_never_drop_waiters_or_flags() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(48, 8).unwrap();
        engine.write_u64(pointer, 0x0000_0002_ffff_ffff).unwrap();
        for (name, expected) in [("pthread_cond_signal", 3), ("pthread_cond_broadcast", 7)] {
            assert_eq!(invoke(&mut engine, name, pointer, 0).unwrap(), 0);
            assert_eq!(
                engine.read_u64(pointer).unwrap(),
                0x0000_0002_0000_0000 | expected
            );
        }
        assert!(matches!(
            invoke(&mut engine, "pthread_cond_signal", 1, 0),
            Err(Error::Unicorn(_))
        ));
    }

    fn exercise_reacquisition(name: &str, timeout: bool) {
        let mut engine = Engine::new().unwrap();
        engine
            .configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        let ts = engine.alloc_data(16, 8).unwrap();
        engine.write_u64(ts, i64::MAX as u64).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, 1).unwrap();
        engine.uc.reg_write(RegisterARM64::X3, ts).unwrap();
        let gate = crate::scheduler::ResumeGate::default();
        let peer = engine.uc.context_init().unwrap();
        engine.scheduler.enqueue(1, 2, peer).unwrap();
        engine.write_u32(cond, 3).unwrap();
        engine.write_u32(mutex, 0x8000).unwrap(); // errorcheck, owner visible
        engine.set_ret(mutex).unwrap();
        threading::call(&mut engine, "pthread_mutex_lock").unwrap();
        assert_eq!(word(&engine, mutex + 4).unwrap(), 1);

        assert!(matches!(
            invoke(&mut engine, name, cond, mutex),
            Err(Error::CondBlocked(p)) if p == cond
        ));
        assert_eq!(engine.read_u64(cond).unwrap(), 0x0000_0001_0000_0003);
        assert_eq!(engine.read_u64(mutex).unwrap(), 0x8000);
        assert_eq!(
            (engine.reg(0).unwrap(), engine.reg(1).unwrap()),
            (cond, mutex)
        );
        gate.park(&mut engine, Wait::Cond(cond), 0x1234).unwrap();

        assert_eq!(
            engine.scheduler.has_timers(),
            name == "pthread_cond_clockwait"
        );
        // Changing the caller's timespec after parking must not affect retries.
        engine.write_u64(ts + 8, u64::MAX).unwrap();
        if timeout {
            // Force the registered deadline to precede the signal.
            engine.scheduler.arm(1, 0);
        }
        // The peer holds the mutex across signal. No decrement until TID 1
        // actually resumes and leaves its condition wait.
        assert_eq!(engine.current_tid, 2);
        engine.set_ret(mutex).unwrap();
        threading::call(&mut engine, "pthread_mutex_lock").unwrap();
        invoke(&mut engine, "pthread_cond_signal", cond, 0).unwrap();
        assert!(!engine.scheduler.has_timers());
        assert_eq!(engine.read_u64(cond).unwrap(), 0x0000_0001_0000_0007);
        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 1);
        assert!(matches!(call(&mut engine, name), Err(Error::ThreadBlocked(p)) if p==mutex));
        assert_eq!(engine.read_u64(cond).unwrap(), 7);
        assert_eq!(engine.read_u64(mutex).unwrap(), 0x0000_0002_0000_8002);
        assert_eq!(
            (engine.reg(0).unwrap(), engine.reg(1).unwrap()),
            (cond, mutex)
        );

        gate.park(&mut engine, Wait::Mutex(mutex), 0x1234).unwrap();
        assert_eq!(engine.current_tid, 2);
        invoke(&mut engine, "pthread_cond_broadcast", cond, 0).unwrap();
        assert_eq!(engine.read_u64(cond).unwrap(), 7);
        engine.set_ret(mutex).unwrap();
        threading::call(&mut engine, "pthread_mutex_unlock").unwrap();
        gate.rotate(&mut engine).unwrap();
        assert_eq!(engine.current_tid, 1);
        call(&mut engine, name).unwrap();
        assert_eq!(engine.reg(0).unwrap(), if timeout { 110 } else { 0 });
        assert!(!engine.scheduler.take_timeout(1, Wait::Cond(cond)));
        assert_eq!(engine.read_u64(cond).unwrap(), 7);
        assert_eq!(engine.read_u64(mutex).unwrap(), 0x0000_0001_0000_8002);
        assert!(!engine.scheduler.is_retry(Wait::Mutex(mutex)));
        engine.cpu_clock.finish().unwrap();
    }

    #[test]
    fn wait_releases_first_then_decrements_before_contended_reacquisition_only_once() {
        exercise_reacquisition("pthread_cond_wait", false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn signal_or_timeout_survives_reacquisition_without_rereading_deadline() {
        exercise_reacquisition("pthread_cond_clockwait", false);
        exercise_reacquisition("pthread_cond_clockwait", true);
    }

    #[test]
    fn valid_past_deadlines_unlock_and_relock_without_resampling_on_retry() {
        use std::time::Duration;
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        let ts = engine.alloc_data(16, 8).unwrap();
        let gate = crate::scheduler::ResumeGate::default();
        for (clock, seconds) in [(0, 0), (0, 1_599_999_999), (2, 99)] {
            engine
                .configure_clock(Duration::from_secs(1_600_000_000), Duration::from_secs(100))
                .unwrap();
            engine.write_u32(cond, clock).unwrap();
            engine.write_u32(mutex, 1).unwrap();
            engine.write_u64(ts, seconds).unwrap();
            engine.uc.reg_write(RegisterARM64::X2, ts).unwrap();
            let name = "pthread_cond_timedwait";
            assert!(
                matches!(invoke(&mut engine, name, cond, mutex),Err(Error::CondBlocked(p)) if p == cond)
            );
            assert_eq!(engine.read_u64(mutex).unwrap(), 0);
            assert_eq!(
                gate.park(&mut engine, Wait::Cond(cond), 0x4000).unwrap(),
                0x4000
            );
            engine
                .configure_clock(Duration::ZERO, Duration::from_secs(100))
                .unwrap();
            engine.uc.reg_write(RegisterARM64::X2, u64::MAX).unwrap();
            assert_eq!(invoke(&mut engine, name, cond, mutex).unwrap(), 110);
            assert_eq!(engine.read_u64(cond).unwrap(), u64::from(clock));
            assert_eq!(engine.read_u64(mutex).unwrap(), 1);
            assert!(!engine.scheduler.has_timers());
        }
    }

    #[test]
    fn unconfigured_absolute_wait_neither_registers_nor_unlocks() {
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        let ts = engine.alloc_data(16, 8).unwrap();
        engine.write_u32(mutex, 2).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, ts).unwrap();
        for name in [
            "pthread_cond_timedwait",
            "pthread_cond_timedwait_monotonic_np",
        ] {
            assert!(matches!(
                invoke(&mut engine, name, cond, mutex),
                Err(Error::Clock(_))
            ));
            assert_eq!(engine.read_u64(cond).unwrap(), 0);
            assert_eq!(engine.read_u64(mutex).unwrap(), 2);
            assert!(!engine.scheduler.has_timers());
        }
    }

    #[test]
    fn invalid_or_negative_deadlines_leave_wait_count_and_lock_untouched() {
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        let ts = engine.alloc_data(16, 8).unwrap();
        engine.write_u32(mutex, 2).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, 2).unwrap();
        engine.uc.reg_write(RegisterARM64::X3, u64::MAX).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_cond_clockwait", u64::MAX, mutex).unwrap(),
            22
        );
        engine.write_u64(ts, u64::MAX).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, ts).unwrap();
        for (ns, expected) in [(1_000_000_000, 22), (0, 110)] {
            engine.write_u64(ts + 8, ns).unwrap();
            assert_eq!(
                invoke(&mut engine, "pthread_cond_timedwait", cond, mutex).unwrap(),
                expected
            );
            assert_eq!(engine.read_u64(cond).unwrap(), 0);
            assert_eq!(engine.read_u64(mutex).unwrap(), 2);
            assert!(!engine.scheduler.has_timers());
        }
    }

    #[test]
    fn readonly_waiter_field_prevents_unlock_even_with_null_deadline() {
        use unicorn_engine::{uc_error, unicorn_const::Prot};
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        engine.write_u32(mutex, 1).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_cond_wait", page, mutex),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(engine.read_u64(page).unwrap(), 0);
        assert_eq!(word(&engine, mutex).unwrap(), 1);
        assert_eq!(
            invoke(&mut engine, "pthread_cond_signal", page, 0).unwrap(),
            0
        );
        engine.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        engine.uc.reg_write(RegisterARM64::X3, 0).unwrap();
        for name in [
            "pthread_cond_timedwait",
            "pthread_cond_timedwait_monotonic_np",
            "pthread_cond_clockwait",
        ] {
            assert!(supports(name));
            assert!(matches!(
                invoke(&mut engine, name, page, mutex),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
            assert_eq!(word(&engine, mutex).unwrap(), 1);
        }
        assert!(!supports("pthread_cond_timedwait_relative_np"));
    }

    #[test]
    fn wait_propagates_mutex_faults_after_registration_and_preserves_arguments() {
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let mutex = engine.alloc_data(40, 8).unwrap();
        engine.write_u32(mutex, 0xffff).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_cond_wait", cond, mutex),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(word(&engine, cond + 4).unwrap(), 1);
        assert_eq!(
            (engine.reg(0).unwrap(), engine.reg(1).unwrap()),
            (cond, mutex)
        );
    }

    #[test]
    fn attributes_use_long_and_output_int_and_validate_values() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(24, 8).unwrap();
        engine.write(pointer, &[0xa5; 24]).unwrap();
        invoke(&mut engine, "pthread_condattr_init", pointer, 0).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0);
        for name in ["pthread_condattr_setclock", "pthread_condattr_setpshared"] {
            assert_eq!(invoke(&mut engine, name, pointer, 1).unwrap(), 0);
            assert_eq!(invoke(&mut engine, name, pointer, u64::MAX).unwrap(), 22);
        }
        assert_eq!(engine.read_u64(pointer).unwrap(), 3);
        invoke(
            &mut engine,
            "pthread_condattr_getclock",
            pointer,
            pointer + 8,
        )
        .unwrap();
        assert_eq!(engine.read(pointer + 8, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(engine.read(pointer + 12, 4).unwrap(), [0xa5; 4]);
        invoke(&mut engine, "pthread_condattr_destroy", pointer, 0).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0xdead_a11d);
    }

    #[test]
    fn guest_broadcast_checks_waiters_and_cleans_hooks_on_memory_error() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(48, 8).unwrap();
        let broadcast = engine.import_stub("pthread_cond_broadcast").unwrap();
        engine.uc.reg_write(RegisterARM64::X19, pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X20, broadcast).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xaa13_03e0,
            0xd63f_0280,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "cond.so".into(),
            base,
            size: 28,
        };
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0);
        engine.write_u32(pointer + 4, 1).unwrap();
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x0000_0001_0000_0004);
        engine.uc.reg_write(RegisterARM64::X19, 0).unwrap();
        assert!(matches!(engine.run_onload(&module), Err(Error::Unicorn(_))));
        engine.uc.reg_write(RegisterARM64::X19, pointer).unwrap();
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0x0000_0001_0000_0008);
    }
}
