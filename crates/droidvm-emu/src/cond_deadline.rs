//! Android 16 LP64 absolute deadlines. See bionic `pthread_cond.cpp`, `pthread_mutex.cpp`,
//! `bionic_time_conversions.h`, `bionic_time_conversions.cpp` and `bionic_futex.cpp`.
//! Each caller chooses when to validate. Clock conversion takes place at futex entry.

use crate::{Engine, Error};

pub(crate) const REALTIME: i32 = 0;
pub(crate) const MONOTONIC: i32 = 1;
const COND_CLOCK_MASK: u32 = 2;
const NS_PER_SEC: i64 = 1_000_000_000;
const EINVAL: u64 = 22;
pub(crate) const ETIMEDOUT: u64 = 110;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Prepared {
    Return(u64),
    Wait(Deadline),
}

// Deliberately consumed on conversion. A resumed waiter uses the scheduler's
// stored outcome without sampling the clocks or rereading the guest timespec.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Deadline {
    Infinite,
    Monotonic(i128),
    Realtime(i128),
}

pub(crate) fn nanoseconds(seconds: i64, nanos: i64) -> i128 {
    i128::from(seconds) * i128::from(NS_PER_SEC) + i128::from(nanos)
}

pub(crate) fn now() -> Result<i128, Error> {
    let (sec, ns) = crate::clocks::read_clock(MONOTONIC)?;
    Ok(nanoseconds(sec, ns))
}

pub(crate) fn prepare(engine: &Engine, name: &str, cond: u64) -> Result<Prepared, Error> {
    let (clock, pointer) = match name {
        "pthread_cond_wait" => return Ok(Prepared::Wait(Deadline::Infinite)),
        "pthread_cond_timedwait" => {
            let state = u32::from_le_bytes(engine.read(cond, 4)?.try_into().unwrap());
            let clock = if state & COND_CLOCK_MASK == 0 {
                REALTIME
            } else {
                MONOTONIC
            };
            (clock, engine.reg(2)?)
        }
        "pthread_cond_timedwait_monotonic_np" => (MONOTONIC, engine.reg(2)?),
        "pthread_cond_clockwait" => {
            // clockid_t is a 32-bit int. Reject it before touching either pointer.
            let clock = engine.reg(2)? as i32;
            if !matches!(clock, REALTIME | MONOTONIC) {
                return Ok(Prepared::Return(EINVAL));
            }
            (clock, engine.reg(3)?)
        }
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    absolute(engine, clock, pointer)
}

pub(crate) fn absolute(engine: &Engine, clock: i32, pointer: u64) -> Result<Prepared, Error> {
    debug_assert!(matches!(clock, REALTIME | MONOTONIC));
    if pointer == 0 {
        return Ok(Prepared::Wait(Deadline::Infinite));
    }

    // check_timespec(ts, true) examines tv_nsec first. A negative original
    // second returns immediately. A valid past deadline still unlocks/relocks.
    let nsec_address = pointer
        .checked_add(8)
        .ok_or_else(|| Error::Allocation("timespec address overflow".into()))?;
    let nanos = i64::from_le_bytes(engine.read(nsec_address, 8)?.try_into().unwrap());
    if !(0..NS_PER_SEC).contains(&nanos) {
        return Ok(Prepared::Return(EINVAL));
    }
    let seconds = i64::from_le_bytes(engine.read(pointer, 8)?.try_into().unwrap());
    if seconds < 0 {
        return Ok(Prepared::Return(ETIMEDOUT));
    }
    let absolute = nanoseconds(seconds, nanos);
    Ok(Prepared::Wait(if clock == REALTIME {
        Deadline::Realtime(absolute)
    } else {
        Deadline::Monotonic(absolute)
    }))
}

pub(crate) struct Timer {
    pub(crate) before_boot: bool,
    remaining: i128,
}

impl Timer {
    pub(crate) fn arm(self, engine: &mut Engine) -> Result<(), Error> {
        engine
            .scheduler
            .arm(engine.current_tid, now()? + self.remaining);
        Ok(())
    }
}

impl Deadline {
    // Bionic bionic_futex.cpp:49–68, bionic_time_conversions.cpp:55–78.
    // Convert clocks entirely in guest time. Only the remaining interval
    // crosses to the scheduler, whose monotonic origin is unrelated.
    pub(crate) fn for_scheduler(self, engine: &Engine) -> Result<Option<Timer>, Error> {
        let Some(absolute) = self.into_monotonic(|id| engine.libc_time(id))? else {
            return Ok(None);
        };
        let (seconds, nanos) = engine.libc_time(MONOTONIC)?;
        let remaining = absolute - nanoseconds(seconds, nanos);
        Ok(Some(Timer {
            before_boot: absolute < 0,
            remaining,
        }))
    }

    pub(crate) fn into_monotonic(
        self,
        mut sample: impl FnMut(i32) -> Result<(i64, i64), Error>,
    ) -> Result<Option<i128>, Error> {
        match self {
            Self::Infinite => Ok(None),
            Self::Monotonic(absolute) => Ok(Some(absolute)),
            Self::Realtime(absolute) => {
                // Bionic samples the new clock before the old one. Preserve
                // signed results even when the translated time predates boot.
                let (mono_sec, mono_ns) = sample(MONOTONIC)?;
                let (real_sec, real_ns) = sample(REALTIME)?;
                Ok(Some(
                    absolute - nanoseconds(real_sec, real_ns) + nanoseconds(mono_sec, mono_ns),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    const TIMED: &str = "pthread_cond_timedwait";
    const MONO: &str = "pthread_cond_timedwait_monotonic_np";
    const CLOCK: &str = "pthread_cond_clockwait";

    fn args(engine: &mut Engine, x2: u64, x3: u64) {
        engine.uc.reg_write(RegisterARM64::X2, x2).unwrap();
        engine.uc.reg_write(RegisterARM64::X3, x3).unwrap();
    }

    fn timespec(engine: &mut Engine, seconds: i64, nanos: i64) -> u64 {
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine.write(pointer, &seconds.to_le_bytes()).unwrap();
        engine.write(pointer + 8, &nanos.to_le_bytes()).unwrap();
        pointer
    }

    #[test]
    fn clock_bit_and_override_use_the_correct_registers_and_ignore_other_flags() {
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        let ts = timespec(&mut engine, 8, 999_999_999);
        let absolute = 8_999_999_999;
        args(&mut engine, ts, u64::MAX);
        engine.write_u32(cond, 0xffff_fffd).unwrap();
        assert_eq!(
            prepare(&engine, TIMED, cond).unwrap(),
            Prepared::Wait(Deadline::Realtime(absolute))
        );
        assert_eq!(
            prepare(&engine, MONO, cond).unwrap(),
            Prepared::Wait(Deadline::Monotonic(absolute))
        );
        engine.write_u32(cond, 2).unwrap();
        assert_eq!(
            prepare(&engine, TIMED, cond).unwrap(),
            Prepared::Wait(Deadline::Monotonic(absolute))
        );
        for (id, expected) in [
            (0, Deadline::Realtime(absolute)),
            (1, Deadline::Monotonic(absolute)),
        ] {
            args(&mut engine, 0xffff_ffff_0000_0000 | id, ts);
            assert_eq!(
                prepare(&engine, CLOCK, cond).unwrap(),
                Prepared::Wait(expected)
            );
        }
    }

    #[test]
    fn invalid_clock_precedes_pointer_access_and_null_means_untimed() {
        let mut engine = Engine::new().unwrap();
        let cond = engine.alloc_data(48, 8).unwrap();
        for id in [2, 7, u64::MAX] {
            args(&mut engine, id, u64::MAX);
            assert_eq!(
                prepare(&engine, CLOCK, 0).unwrap(),
                Prepared::Return(EINVAL)
            );
        }
        for (name, x2, x3) in [
            ("pthread_cond_wait", u64::MAX, u64::MAX),
            (TIMED, 0, u64::MAX),
            (MONO, 0, u64::MAX),
            (CLOCK, 1, 0),
            (CLOCK, 0, 0),
        ] {
            args(&mut engine, x2, x3);
            assert_eq!(
                prepare(&engine, name, cond).unwrap(),
                Prepared::Wait(Deadline::Infinite)
            );
        }
        assert_eq!(
            Deadline::Infinite
                .into_monotonic(|_| panic!("unexpected sampling"))
                .unwrap(),
            None
        );
        args(&mut engine, u64::MAX, 0);
        assert!(matches!(
            prepare(&engine, MONO, cond),
            Err(Error::Allocation(_))
        ));
        assert!(matches!(
            prepare(&engine, "pthread_cond_timedwait_relative_np", cond),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn signed_timespec_validation_precedes_unlock_and_preserves_guest_errno() {
        let mut engine = Engine::new().unwrap();
        crate::clocks::set_errno(&mut engine, 77).unwrap();
        for (seconds, nanos, result) in [
            (i64::MIN, -1, EINVAL),
            (-1, NS_PER_SEC, EINVAL),
            (1, i64::MIN, EINVAL),
            (1, i64::MAX, EINVAL),
            (-1, 0, ETIMEDOUT),
            (i64::MIN, NS_PER_SEC - 1, ETIMEDOUT),
        ] {
            let ts = timespec(&mut engine, seconds, nanos);
            args(&mut engine, ts, 0);
            assert_eq!(prepare(&engine, MONO, 0).unwrap(), Prepared::Return(result));
        }
        for seconds in [0, i64::MAX] {
            let ts = timespec(&mut engine, seconds, 0);
            args(&mut engine, ts, 0);
            let Prepared::Wait(deadline) = prepare(&engine, MONO, 0).unwrap() else {
                panic!("valid deadline rejected")
            };
            assert_eq!(
                deadline
                    .into_monotonic(|_| panic!("unexpected sampling"))
                    .unwrap(),
                Some(i128::from(seconds) * 1_000_000_000)
            );
        }
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }

    #[test]
    fn realtime_samples_once_in_bionic_order_with_signed_borrow_and_carry() {
        for (absolute, expected) in [
            (nanoseconds(100, 50), 1_999_999_950),
            (nanoseconds(102, 999_999_999), 4_999_999_899),
            (0, -98_000_000_100),
        ] {
            let mut sampled = Vec::new();
            let translated = Deadline::Realtime(absolute)
                .into_monotonic(|id| {
                    sampled.push(id);
                    match id {
                        MONOTONIC => Ok((2, 200)),
                        REALTIME => Ok((100, 300)),
                        _ => panic!("unexpected clock"),
                    }
                })
                .unwrap();
            assert_eq!(sampled, [MONOTONIC, REALTIME]);
            assert_eq!(translated, Some(expected));
        }
    }

    #[test]
    fn wide_conversion_and_clock_failure_do_not_wrap_or_supply_a_fake_time() {
        let absolute = nanoseconds(i64::MAX, NS_PER_SEC - 1);
        let result = Deadline::Realtime(absolute)
            .into_monotonic(|id| {
                if id == MONOTONIC {
                    Ok((i64::MAX, 0))
                } else {
                    Ok((i64::MIN, 0))
                }
            })
            .unwrap();
        assert_eq!(
            result,
            Some(absolute + i128::from(u64::MAX) * 1_000_000_000)
        );
        let carry = Deadline::Realtime(nanoseconds(8, 999_999_999))
            .into_monotonic(|id| {
                if id == MONOTONIC {
                    Ok((3, 200))
                } else {
                    Ok((8, 100))
                }
            })
            .unwrap();
        assert_eq!(carry, Some(4_000_000_099));
        let result = Deadline::Realtime(0)
            .into_monotonic(|_| Err(Error::Clock("sample unavailable".into())));
        assert!(matches!(result, Err(Error::Clock(_))));
    }
}
