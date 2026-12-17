//! Linux `futex(2)` on the `AArch64` guest.
//!
//! The wait set lives in the shared scheduler: a waiter parks on
//! `Wait::Mutex(address)` exactly as a contended `pthread_mutex_lock` does, so
//! a futex word and a bionic mutex that name the same address see each other.
//!
//! Source: Linux `kernel/futex/`, bionic `libc/bionic/bionic_futex.cpp`.
use super::{Abi, Engine, Error};
use crate::scheduler::Wait;

const FUTEX_WAIT: u32 = 0;
const FUTEX_WAKE: u32 = 1;
const FUTEX_FD: u32 = 2;
const FUTEX_REQUEUE: u32 = 3;
const FUTEX_CMP_REQUEUE: u32 = 4;
const FUTEX_WAKE_OP: u32 = 5;
const FUTEX_LOCK_PI: u32 = 6;
const FUTEX_UNLOCK_PI: u32 = 7;
const FUTEX_TRYLOCK_PI: u32 = 8;
const FUTEX_WAIT_BITSET: u32 = 9;
const FUTEX_WAKE_BITSET: u32 = 10;

const FUTEX_CMD_MASK: u32 = !(FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME);
const FUTEX_PRIVATE_FLAG: u32 = 128;
const FUTEX_CLOCK_REALTIME: u32 = 256;

const EAGAIN: u32 = 11;
const EINVAL: u32 = 22;
const ENOSYS: u32 = 38;
const ETIMEDOUT: u32 = 110;
const NS_PER_SEC: i128 = 1_000_000_000;

/// Read the 32-bit word a waiter compares against.
fn word(engine: &Engine, address: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        engine.read(address, 4)?.try_into().unwrap(),
    ))
}

/// Resolve a relative `struct timespec` into a monotonic deadline.
///
/// `futex` takes a *relative* timeout, unlike the absolute deadlines bionic's
/// pthread entry points pass. A null pointer waits forever.
fn deadline(engine: &Engine, pointer: u64) -> Result<Option<i128>, Error> {
    if pointer == 0 {
        return Ok(None);
    }
    let nsec_address = pointer
        .checked_add(8)
        .ok_or_else(|| Error::Allocation("timespec address overflow".into()))?;
    let nanos = i64::from_le_bytes(engine.read(nsec_address, 8)?.try_into().unwrap());
    if !(0..NS_PER_SEC as i64).contains(&nanos) {
        return Ok(Some(-1));
    }
    let seconds = i64::from_le_bytes(engine.read(pointer, 8)?.try_into().unwrap());
    if seconds < 0 {
        return Ok(Some(-1));
    }
    let relative = i128::from(seconds) * NS_PER_SEC + i128::from(nanos);
    Ok(Some(crate::cond_deadline::now()? + relative))
}

/// Park the caller on `address`, or return the errno a failed wait reports.
fn wait(
    engine: &mut Engine,
    address: u64,
    value: u32,
    timeout: u64,
    realtime: bool,
    abi: Abi,
) -> Result<(), Error> {
    // Android common 6.12 kernel/futex/waitwake.c:671–684. A replay
    // completes the previous wait even if the owner has changed the word.
    let key = Wait::Mutex(address);
    // A resumed waiter replays this import with the stored outcome; it must
    // not sample the clock or re-read the word a second time.
    if engine.scheduler.take_retry(key) {
        if engine.scheduler.take_timeout(engine.current_tid, key) {
            return abi.failure(engine, ETIMEDOUT);
        }
        return engine.set_ret(0);
    }
    // kernel/futex/syscalls.c:91–95,149–181. Validate the relative
    // timeout before do_futex checks flags and the compared word.
    let end = deadline(engine, timeout)?;
    if end.is_some_and(|value| value < 0) {
        return abi.failure(engine, EINVAL);
    }
    if realtime {
        return abi.failure(engine, ENOSYS);
    }
    if word(engine, address)? != value {
        return abi.failure(engine, EAGAIN);
    }
    if let Some(end) = end {
        engine.scheduler.arm(engine.current_tid, end);
    }
    Err(Error::ThreadBlocked(address))
}

fn wake(engine: &mut Engine, address: u64, count: u32) -> Result<(), Error> {
    let key = Wait::Mutex(address);
    engine.scheduler.poll_timers()?;
    let mut woken = 0_u32;
    while woken < count && engine.scheduler.has_waiter(key) {
        engine.scheduler.wake_one(key)?;
        woken += 1;
    }
    // Waking an empty wait set is a success that reports zero, not an error.
    engine.set_ret(u64::from(woken))
}

pub(super) fn call(engine: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let address = engine.reg(base)?;
    let operation = engine.reg(base + 1)? as u32;
    let value = engine.reg(base + 2)? as u32;
    let timeout = engine.reg(base + 3)?;
    let command = operation & FUTEX_CMD_MASK;
    match command {
        FUTEX_WAIT => wait(
            engine,
            address,
            value,
            timeout,
            operation & FUTEX_CLOCK_REALTIME != 0,
            abi,
        ),
        FUTEX_WAKE if operation & FUTEX_CLOCK_REALTIME == 0 => wake(engine, address, value),
        // PI mutexes, requeues and the deprecated descriptor form are not
        // reachable from the guest paths this VM models.
        FUTEX_FD | FUTEX_REQUEUE | FUTEX_CMP_REQUEUE | FUTEX_WAKE_OP | FUTEX_LOCK_PI
        | FUTEX_UNLOCK_PI | FUTEX_TRYLOCK_PI | FUTEX_WAIT_BITSET | FUTEX_WAKE_BITSET => {
            abi.failure(engine, ENOSYS)
        }
        _ => abi.failure(engine, ENOSYS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn args(engine: &mut Engine, address: u64, operation: u32, value: u32, timeout: u64) {
        for (register, v) in [
            (RegisterARM64::X0, address),
            (RegisterARM64::X1, u64::from(operation)),
            (RegisterARM64::X2, u64::from(value)),
            (RegisterARM64::X3, timeout),
        ] {
            engine.uc.reg_write(register, v).unwrap();
        }
    }

    fn word_at(engine: &mut Engine, value: u32) -> u64 {
        let address = engine.alloc_data(4, 4).unwrap();
        engine.write(address, &value.to_le_bytes()).unwrap();
        address
    }

    fn timespec(engine: &mut Engine, seconds: i64, nanos: i64) -> u64 {
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine.write(pointer, &seconds.to_le_bytes()).unwrap();
        engine.write(pointer + 8, &nanos.to_le_bytes()).unwrap();
        pointer
    }

    #[test]
    fn a_mismatched_word_never_parks_and_reports_eagain() {
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 7);
        args(&mut engine, address, FUTEX_WAIT, 9, 0);
        call(&mut engine, 0, Abi::Raw).unwrap();
        // Raw SVC reports a negative errno in x0.
        assert_eq!(engine.reg(0).unwrap() as i64, -i64::from(EAGAIN));
    }

    #[test]
    fn private_is_allowed_but_realtime_is_invalid_for_wait_and_wake() {
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 7);
        args(&mut engine, address, FUTEX_WAIT | FUTEX_PRIVATE_FLAG, 9, 0);
        call(&mut engine, 0, Abi::Raw).unwrap();
        assert_eq!(engine.reg(0).unwrap() as i64, -i64::from(EAGAIN));
        let bad = timespec(&mut engine, 0, -1);
        let valid = timespec(&mut engine, 2, 0);
        for (op, timeout, expected) in [
            (FUTEX_WAIT, bad, EINVAL),
            (FUTEX_WAIT | FUTEX_CLOCK_REALTIME, bad, EINVAL),
            (FUTEX_WAIT | FUTEX_CLOCK_REALTIME, valid, ENOSYS),
            (FUTEX_WAKE | FUTEX_CLOCK_REALTIME, bad, ENOSYS),
            (FUTEX_WAIT | 512, 0, ENOSYS),
        ] {
            args(&mut engine, address, op | FUTEX_PRIVATE_FLAG, 9, timeout);
            call(&mut engine, 0, Abi::Raw).unwrap();
            assert_eq!(engine.reg(0).unwrap() as i64, -i64::from(expected));
            assert!(!engine.scheduler.has_timers());
        }
    }

    #[test]
    fn retry_consumes_a_stored_wake_or_timeout_before_reading_the_word_and_timespec() {
        use crate::scheduler::ResumeGate;
        for expired in [true, false] {
            let mut e = Engine::new().unwrap();
            let gate = ResumeGate::default();
            let peer = e.uc.context_init().unwrap();
            e.scheduler.enqueue(1, 2, peer).unwrap();
            let address = word_at(&mut e, 7);
            let valid = timespec(&mut e, 60, 0);
            args(&mut e, address, FUTEX_WAIT, 7, valid);
            assert!(matches!(
                call(&mut e, 0, Abi::Raw),
                Err(Error::ThreadBlocked(_))
            ));
            gate.park(&mut e, Wait::Mutex(address), 0x4000).unwrap();
            e.write_u32(address, 8).unwrap();
            e.write_u64(valid + 8, u64::MAX).unwrap();
            if expired {
                e.scheduler.arm(1, 0);
            }
            args(&mut e, address, FUTEX_WAKE, 1, 0);
            call(&mut e, 0, Abi::Raw).unwrap();
            assert_eq!(e.reg(0).unwrap(), u64::from(!expired));
            gate.rotate(&mut e).unwrap();
            call(&mut e, 0, Abi::Raw).unwrap();
            assert_eq!(
                e.reg(0).unwrap() as i64,
                if expired { -i64::from(ETIMEDOUT) } else { 0 }
            );
            assert!(!e.scheduler.has_timers());
            args(&mut e, address, FUTEX_WAIT, 7, 0);
            call(&mut e, 0, Abi::Raw).unwrap();
            assert_eq!(e.reg(0).unwrap() as i64, -i64::from(EAGAIN));
            e.cpu_clock.finish().unwrap();
        }
    }

    #[test]
    fn waking_a_word_nobody_waits_on_reports_zero_rather_than_an_error() {
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 0);
        args(&mut engine, address, FUTEX_WAKE, u32::MAX, 0);
        call(&mut engine, 0, Abi::Raw).unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
    }

    #[test]
    fn a_matching_word_parks_the_caller_on_the_shared_wait_key() {
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 3);
        args(&mut engine, address, FUTEX_WAIT, 3, 0);
        assert!(matches!(
            call(&mut engine, 0, Abi::Raw),
            Err(Error::ThreadBlocked(blocked)) if blocked == address
        ));
    }

    #[test]
    fn a_relative_timeout_becomes_a_deadline_and_an_invalid_one_is_einval() {
        let mut engine = Engine::new().unwrap();
        // A well-formed relative timeout arms a deadline on the waiting thread.
        let address = word_at(&mut engine, 3);
        let valid = timespec(&mut engine, 5, 0);
        args(&mut engine, address, FUTEX_WAIT, 3, valid);
        assert!(matches!(
            call(&mut engine, 0, Abi::Raw),
            Err(Error::ThreadBlocked(_))
        ));
        assert!(engine.scheduler.has_deadline(engine.current_tid));

        // tv_nsec out of range is rejected before the thread is parked.
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 3);
        let invalid = timespec(&mut engine, 0, 1_000_000_000);
        args(&mut engine, address, FUTEX_WAIT, 3, invalid);
        call(&mut engine, 0, Abi::Raw).unwrap();
        assert_eq!(engine.reg(0).unwrap() as i64, -i64::from(EINVAL));
    }

    #[test]
    fn an_unreadable_word_is_a_host_failure_rather_than_a_guest_errno() {
        let mut engine = Engine::new().unwrap();
        args(&mut engine, u64::MAX, FUTEX_WAIT, 0, 0);
        assert!(call(&mut engine, 0, Abi::Raw).is_err());
    }

    #[test]
    fn operations_this_vm_does_not_model_report_enosys() {
        let mut engine = Engine::new().unwrap();
        let address = word_at(&mut engine, 0);
        for operation in [
            FUTEX_FD,
            FUTEX_REQUEUE,
            FUTEX_CMP_REQUEUE,
            FUTEX_WAKE_OP,
            FUTEX_LOCK_PI,
            FUTEX_UNLOCK_PI,
            FUTEX_TRYLOCK_PI,
            FUTEX_WAIT_BITSET,
            FUTEX_WAKE_BITSET,
            99,
        ] {
            args(&mut engine, address, operation, 0, 0);
            call(&mut engine, 0, Abi::Raw).unwrap();
            assert_eq!(
                engine.reg(0).unwrap() as i64,
                -i64::from(ENOSYS),
                "operation {operation}"
            );
        }
    }
}
