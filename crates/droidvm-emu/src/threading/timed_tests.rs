// Android 16 bionic pthread_mutex.cpp, NormalMutexLock and
// MutexLockWithTimeout. Check the guest futex word as well as the result.
use super::{read_u32, supports, write_state, EAGAIN, EDEADLK, EINVAL};
use crate::{clocks, tls, Engine, Error, RegisterARM64};

const CLOCKLOCK: &str = "pthread_mutex_clocklock";
const CALLS: [(&str, u64); 4] = [
    ("pthread_mutex_timedlock", 0),
    ("pthread_mutex_timedlock_monotonic_np", 0),
    (CLOCKLOCK, 0),
    (CLOCKLOCK, 0xffff_ffff_0000_0001), // clockid_t consumes W1, not X1
];

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let mutex = e.alloc_data(56, 8).unwrap();
    e.write(mutex, &[0; 56]).unwrap();
    (e, mutex, mutex + 40)
}

fn invoke(
    e: &mut Engine,
    mutex: u64,
    (name, clock): (&str, u64),
    deadline: u64,
) -> Result<u64, Error> {
    assert!(supports(name));
    let (x1, x2) = if name == CLOCKLOCK {
        (clock, deadline)
    } else {
        (deadline, u64::MAX)
    };
    clocks::set_errno(e, 71)?;
    e.set_ret(mutex)?;
    e.uc.reg_write(RegisterARM64::X1, x1)?;
    e.uc.reg_write(RegisterARM64::X2, x2)?;
    let result = e.dispatch_host_import(name);
    assert_eq!(read_u32(e, tls::errno_address(e)?)?, 71);
    result?;
    e.reg(0)
}

#[test]
fn immediate_acquisition_and_owner_paths_do_not_read_the_deadline() {
    let (mut e, m, _) = fixture();
    for entry in CALLS {
        for kind in [0u16, 0x2000, 0x4000, 0x8000] {
            e.write_u64(m, u64::from(kind)).unwrap();
            assert_eq!(invoke(&mut e, m, entry, u64::MAX).unwrap(), 0);
            assert_eq!(read_u32(&e, m).unwrap(), u32::from(kind | 1));
            let owner = if kind < 0x4000 { 0 } else { e.current_tid };
            assert_eq!(read_u32(&e, m + 4).unwrap(), owner);
            if kind == 0x8000 {
                assert_eq!(invoke(&mut e, m, entry, u64::MAX).unwrap(), EDEADLK);
                assert_eq!(read_u32(&e, m).unwrap(), 0x8001);
            } else if kind == 0x4000 {
                assert_eq!(invoke(&mut e, m, entry, u64::MAX).unwrap(), 0);
                assert_eq!(read_u32(&e, m).unwrap(), 0x4005);
                write_state(&mut e, m, 0x5ffe).unwrap();
                assert_eq!(invoke(&mut e, m, entry, u64::MAX).unwrap(), EAGAIN);
                assert_eq!(read_u32(&e, m).unwrap(), 0x5ffe);
            }
        }
        assert!(!e.scheduler.has_timers());
    }
}

#[test]
fn invalid_clock_checks_destroyed_mutex_before_returning_einval() {
    let (mut e, m, _) = fixture();
    for clock in [2, u64::MAX] {
        assert_eq!(
            invoke(&mut e, m, (CLOCKLOCK, clock), u64::MAX).unwrap(),
            EINVAL
        );
        assert_eq!(e.read_u64(m).unwrap(), 0);
    }
    write_state(&mut e, m, u16::MAX).unwrap();
    assert!(matches!(
        invoke(&mut e, m, (CLOCKLOCK, 2), u64::MAX),
        Err(Error::GuestAbort(_))
    ));
    assert!(!e.scheduler.has_timers());
}

#[test]
fn busy_mutex_validates_nsec_first_and_promotes_contention_in_bionic_order() {
    let (mut e, m, ts) = fixture();
    for entry in CALLS {
        for (sec, ns, code) in [
            (-1_i64, -1_i64, EINVAL),
            (0, 1_000_000_000, EINVAL),
            (-1, 999_999_999, 110),
        ] {
            e.write(ts, &sec.to_le_bytes()).unwrap();
            e.write(ts + 8, &ns.to_le_bytes()).unwrap();
            // NormalMutexLock checks before the exchange. Recursive and
            // error-check locks promote first, preserving owner and depth.
            for (before, after) in [
                (0x0001u16, 0x0001u32),
                (0x2001, 0x2001),
                (0x4005, 0x4006),
                (0x8001, 0x8002),
            ] {
                write_state(&mut e, m, before).unwrap();
                e.write_u32(m + 4, 27).unwrap();
                assert_eq!(invoke(&mut e, m, entry, ts).unwrap(), code);
                assert_eq!(read_u32(&e, m).unwrap(), after);
                assert_eq!(read_u32(&e, m + 4).unwrap(), 27);
                assert!(!e.scheduler.has_timers());
            }
        }
    }
}

#[test]
fn null_timespec_on_a_busy_lock_waits_without_arming_a_timer() {
    let (mut e, m, _) = fixture();
    for entry in CALLS {
        write_state(&mut e, m, 1).unwrap();
        assert!(matches!(invoke(&mut e, m, entry, 0), Err(Error::ThreadBlocked(p)) if p == m));
        assert_eq!(read_u32(&e, m).unwrap(), 2);
        assert!(!e.scheduler.has_timers());
    }
}

#[test]
fn contended_absolute_wait_requires_guest_clocks() {
    let (mut e, m, ts) = fixture();
    for entry in CALLS {
        write_state(&mut e, m, 1).unwrap();
        assert!(matches!(invoke(&mut e, m, entry, ts), Err(Error::Clock(_))));
        assert!(!e.scheduler.has_timers());
    }
}
