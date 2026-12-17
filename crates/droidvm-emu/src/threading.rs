//! Android 16 LP64 non-PI mutex ABI. State lives in guest memory.
//! Source: Bionic android-16.0.0_r1/libc/bionic/pthread_mutex.cpp.
//! Contended waits are parked by the scheduler at the same import PC.
use crate::{
    cond_deadline::{self, Prepared, MONOTONIC, REALTIME},
    scheduler::Wait,
    Engine, Error,
};

const EBUSY: u64 = 16;
const EINVAL: u64 = 22;
const EDEADLK: u64 = 35;
const EPERM: u64 = 1;
const EAGAIN: u64 = 11;
const COUNTER: u16 = 0x1ffc;
const TYPE_SHARED: u16 = 0xe000;
const LOCK_BITS: u16 = 3;
const UNCONTENDED: u16 = 1;
const CONTENDED: u16 = 2;

pub fn supports(name: &str) -> bool {
    matches!(
        name,
        "pthread_mutex_init"
            | "pthread_mutex_destroy"
            | "pthread_mutex_lock"
            | "pthread_mutex_trylock"
            | "pthread_mutex_timedlock"
            | "pthread_mutex_timedlock_monotonic_np"
            | "pthread_mutex_clocklock"
            | "pthread_mutex_unlock"
            | "pthread_mutexattr_init"
            | "pthread_mutexattr_destroy"
            | "pthread_mutexattr_settype"
            | "pthread_mutexattr_gettype"
    )
}

#[cfg(test)]
fn read_u32(engine: &Engine, address: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        engine.read(address, 4)?.try_into().unwrap(),
    ))
}

fn write_state(engine: &mut Engine, address: u64, state: u16) -> Result<(), Error> {
    engine.write(address, &state.to_le_bytes())
}

// A single host dispatch is atomic with respect to other guest contexts. In
// particular the scheduler must park the context before running another TID.
fn contend(
    engine: &mut Engine,
    address: u64,
    state: u16,
    padding: u16,
    clock: i32,
    pointer: u64,
) -> Result<(), Error> {
    // NonPI::MutexLockWithTimeout promotes a busy recursive/errorcheck
    // mutex before validating the timeout. NormalMutexLock validates first.
    let normal = state >> 14 == 0;
    if !normal && state & LOCK_BITS == UNCONTENDED {
        write_state(engine, address, (state & !LOCK_BITS) | CONTENDED)?;
    }
    let deadline = match cond_deadline::absolute(engine, clock, pointer)? {
        Prepared::Return(code) => return engine.set_ret(code),
        Prepared::Wait(deadline) => deadline,
    };
    if normal {
        write_state(engine, address, (state & TYPE_SHARED) | CONTENDED)?;
    }
    // The LP64 futex compares a 32-bit word to a zero-extended 16-bit state.
    // A bad padding half-word would cause repeated EAGAIN, never a real sleep.
    if padding != 0 || address % 4 != 0 {
        return Err(Error::Scheduler(format!(
            "cannot wait on malformed LP64 mutex futex at {address:#x}"
        )));
    }
    if let Some(end) = deadline.into_monotonic(crate::clocks::read_clock)? {
        engine.scheduler.arm(engine.current_tid, end);
    }
    Err(Error::ThreadBlocked(address))
}

fn initialize(engine: &mut Engine, address: u64, argument: u64) -> Result<u64, Error> {
    // LP64 pthread_mutex_t has 40 bytes and 4-byte alignment.
    let attr = if argument == 0 {
        0
    } else {
        engine.read_u64(argument)?
    };
    if attr & 0x20 != 0 {
        return Err(Error::UnsupportedImport(
            "priority-inheritance mutex".into(),
        ));
    }
    engine.write(address, &[0; 40])?;
    let kind = attr & 15;
    if kind > 2 {
        return Ok(EINVAL);
    }

    let state = ((kind as u16) << 14) | (((attr & 0x10) as u16) << 9);
    write_state(engine, address, state)?;
    Ok(0)
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let address = engine.reg(0)?;
    let argument = engine.reg(1)?;
    let key = Wait::Mutex(address);
    let blocking = matches!(
        name,
        "pthread_mutex_lock"
            | "pthread_mutex_clocklock"
            | "pthread_mutex_timedlock"
            | "pthread_mutex_timedlock_monotonic_np"
    );
    let retry = blocking && engine.scheduler.take_retry(key);
    // A completed futex timeout wins even if someone unlocked before this
    // thread was scheduled. Do not touch either guest pointer on that path.
    if retry && engine.scheduler.take_timeout(engine.current_tid, key) {
        return engine.set_ret(cond_deadline::ETIMEDOUT);
    }
    let result = if name.starts_with("pthread_mutexattr_") {
        attribute_call(engine, name, address, argument)?
    } else if name == "pthread_mutex_init" {
        initialize(engine, address, argument)?
    } else {
        let bytes = engine.read(address, 8)?;
        let state = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        let owner = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let kind = state >> 14;
        let locked = state & LOCK_BITS != 0;
        let tid = engine.current_tid;
        if state == u16::MAX {
            return Err(Error::GuestAbort(format!(
                "{name} called on destroyed mutex"
            )));
        }
        // Bionic checks destroyed mutexes even for an invalid clock ID.
        if name == "pthread_mutex_clocklock" && !matches!(argument as i32, REALTIME | MONOTONIC) {
            return engine.set_ret(EINVAL);
        }
        if kind == 3 {
            return Err(Error::UnsupportedImport(
                "priority-inheritance mutex".into(),
            ));
        }
        match name {
            "pthread_mutex_destroy" => {
                if locked {
                    EBUSY
                } else {
                    write_state(engine, address, u16::MAX)?;
                    0
                }
            }
            "pthread_mutex_unlock" => {
                if kind != 0 && owner != tid {
                    EPERM
                } else if kind == 1 && state & COUNTER != 0 {
                    write_state(engine, address, state - 4)?;
                    0
                } else {
                    if kind != 0 {
                        engine.write_u32(address + 4, 0)?;
                    }
                    write_state(engine, address, state & TYPE_SHARED)?;
                    if state & LOCK_BITS == CONTENDED {
                        engine.scheduler.poll_timers()?;
                        engine.scheduler.wake_one(key)?;
                    }
                    0
                }
            }
            _ if blocking || name == "pthread_mutex_trylock" => {
                if !locked {
                    // A woken lock attempt stays on the slow path. Even after
                    // acquiring it must wake the next sleeper on final unlock.
                    let acquired = if retry { CONTENDED } else { UNCONTENDED };
                    write_state(engine, address, (state & TYPE_SHARED) | acquired)?;
                    if kind != 0 {
                        engine.write_u32(address + 4, tid)?;
                    }
                    0
                } else if kind == 1 && owner == tid {
                    if state & COUNTER == COUNTER {
                        EAGAIN
                    } else {
                        write_state(engine, address, state + 4)?;
                        0
                    }
                } else if name == "pthread_mutex_trylock" {
                    EBUSY
                } else if kind == 2 && owner == tid {
                    EDEADLK
                } else {
                    let padding = u16::from_le_bytes(bytes[2..4].try_into().unwrap());
                    let (clock, pointer) = match name {
                        "pthread_mutex_timedlock" => (REALTIME, argument),
                        "pthread_mutex_timedlock_monotonic_np" => (MONOTONIC, argument),
                        "pthread_mutex_clocklock" => (argument as i32, engine.reg(2)?),
                        _ => (MONOTONIC, 0),
                    };
                    return contend(engine, address, state, padding, clock, pointer);
                }
            }
            _ => return Err(Error::UnsupportedImport(name.into())),
        }
    };
    engine.set_ret(result)
}

fn attribute_call(
    engine: &mut Engine,
    name: &str,
    address: u64,
    argument: u64,
) -> Result<u64, Error> {
    Ok(match name {
        "pthread_mutexattr_init" => {
            engine.write_u64(address, 0)?;
            0
        }
        "pthread_mutexattr_destroy" => {
            engine.write_u64(address, u64::MAX)?;
            0
        }
        "pthread_mutexattr_settype" => {
            if argument as u32 > 2 {
                EINVAL
            } else {
                let attr = engine.read_u64(address)?;
                engine.write_u64(address, (attr & !15) | u64::from(argument as u32))?;
                0
            }
        }
        "pthread_mutexattr_gettype" => {
            let kind = engine.read_u64(address)? & 15;
            if kind > 2 {
                EINVAL
            } else {
                engine.write_u32(argument, kind as u32)?;
                0
            }
        }
        _ => return Err(Error::UnsupportedImport(name.into())),
    })
}

#[cfg(test)]
mod timed_tests;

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

    fn fixture(kind: u32) -> (Engine, u64) {
        let mut engine = Engine::new().unwrap();
        let mutex = engine.alloc_data(48, 8).unwrap();
        engine.write_u64(mutex + 40, u64::from(kind)).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_init", mutex, mutex + 40).unwrap(),
            0
        );
        (engine, mutex)
    }

    #[test]
    fn static_initializers_and_unsupported_pi_are_explicit() {
        let mut engine = Engine::new().unwrap();
        let mutex = engine.alloc_data(48, 8).unwrap();
        for state in [0_u16, 0x4000, 0x8000] {
            engine.write(mutex, &[0; 40]).unwrap();
            write_state(&mut engine, mutex, state).unwrap();
            assert_eq!(
                invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
                0
            );
            assert_eq!(engine.read(mutex, 2).unwrap(), (state | 1).to_le_bytes());
            assert_eq!(
                invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
                0
            );
            assert_eq!(engine.read(mutex, 2).unwrap(), state.to_le_bytes());
        }
        engine.write_u32(mutex + 40, 0x20).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_init", mutex, mutex + 40),
            Err(Error::UnsupportedImport(_))
        ));
        write_state(&mut engine, mutex, 0xc000).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn normal_static_mutex_tracks_lock_busy_destroy_and_unlock() {
        let (mut engine, mutex) = fixture(0);
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
            0
        );
        assert_eq!(engine.read(mutex, 2).unwrap(), [1, 0]);
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_trylock", mutex, 0).unwrap(),
            EBUSY
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_destroy", mutex, 0).unwrap(),
            EBUSY
        );
        assert!(
            matches!(invoke(&mut engine, "pthread_mutex_lock", mutex, 0), Err(Error::ThreadBlocked(p)) if p == mutex)
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
            0
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_destroy", mutex, 0).unwrap(),
            0
        );
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0),
            Err(Error::GuestAbort(_))
        ));
    }

    #[test]
    fn recursive_counts_and_foreign_owner_checks_are_preserved() {
        let (mut engine, mutex) = fixture(1);
        for expected in [0x4001_u16, 0x4005] {
            assert_eq!(
                invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
                0
            );
            assert_eq!(engine.read(mutex, 2).unwrap(), expected.to_le_bytes());
        }
        engine.current_tid = 2;
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
            EPERM
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_trylock", mutex, 0).unwrap(),
            EBUSY
        );
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0),
            Err(Error::ThreadBlocked(_))
        ));
        assert_eq!(read_u32(&engine, mutex).unwrap(), 0x4006);
        assert_eq!(read_u32(&engine, mutex + 4).unwrap(), 1);
        engine.current_tid = 1;
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
            0
        );
        assert_eq!(engine.read(mutex, 2).unwrap(), 0x4002_u16.to_le_bytes());
        engine.write(mutex, &0x5ffe_u16.to_le_bytes()).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
            EAGAIN
        );
        assert_eq!(engine.read(mutex, 2).unwrap(), 0x5ffe_u16.to_le_bytes());
        engine.write(mutex, &0x4002_u16.to_le_bytes()).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
            0
        );
        assert_eq!(read_u32(&engine, mutex + 4).unwrap(), 0);
    }

    #[test]
    fn contention_preserves_flags_owner_arguments_and_errno_but_trylock_never_waits() {
        for kind in [0, 1, 2] {
            let (mut engine, mutex) = fixture(kind | 0x10);
            let flags = (kind << 14) | 0x2000;
            let owner = u32::from(kind != 0);
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap();
            engine.current_tid = 2;
            crate::clocks::set_errno(&mut engine, 79).unwrap();
            assert_eq!(
                invoke(&mut engine, "pthread_mutex_trylock", mutex, 0).unwrap(),
                EBUSY
            );
            assert_eq!(read_u32(&engine, mutex).unwrap(), flags | 1);
            for _ in 0..2 {
                assert!(matches!(
                    invoke(&mut engine, "pthread_mutex_lock", mutex, 0),
                    Err(Error::ThreadBlocked(p)) if p == mutex
                ));
                assert_eq!(engine.reg(0).unwrap(), mutex);
                assert_eq!(read_u32(&engine, mutex).unwrap(), flags | 2);
                assert_eq!(read_u32(&engine, mutex + 4).unwrap(), owner);
            }
            assert_eq!(
                read_u32(&engine, crate::tls::errno_address(&engine).unwrap()).unwrap(),
                79
            );
            engine.current_tid = 1;
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap();
            assert_eq!(read_u32(&engine, mutex).unwrap(), flags);
            assert_eq!(read_u32(&engine, mutex + 4).unwrap(), 0);
        }
    }

    #[test]
    fn malformed_futex_word_does_not_park_or_overwrite_padding() {
        let (mut engine, mutex) = fixture(0);
        engine.write_u32(mutex, 0x4321_0001).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0),
            Err(Error::Scheduler(_))
        ));
        assert_eq!(read_u32(&engine, mutex).unwrap(), 0x4321_0002);
        engine.write_u32(mutex + 2, 1).unwrap();
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", mutex + 2, 0),
            Err(Error::Scheduler(_))
        ));
    }

    #[test]
    fn errorcheck_distinguishes_self_deadlock_from_busy() {
        let (mut engine, mutex) = fixture(2);
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap(),
            EPERM
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
            0
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_lock", mutex, 0).unwrap(),
            EDEADLK
        );
        assert_eq!(
            invoke(&mut engine, "pthread_mutex_trylock", mutex, 0).unwrap(),
            EBUSY
        );
    }

    #[test]
    fn attributes_write_long_but_getters_write_int() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine.write(pointer, &[0xaa; 16]).unwrap();
        assert_eq!(
            invoke(&mut engine, "pthread_mutexattr_init", pointer, 0).unwrap(),
            0
        );
        assert_eq!(engine.read(pointer, 8).unwrap(), [0; 8]);
        assert_eq!(engine.read(pointer + 8, 8).unwrap(), [0xaa; 8]);
        assert_eq!(
            invoke(&mut engine, "pthread_mutexattr_settype", pointer, 2).unwrap(),
            0
        );
        assert_eq!(
            invoke(
                &mut engine,
                "pthread_mutexattr_gettype",
                pointer,
                pointer + 8
            )
            .unwrap(),
            0
        );
        assert_eq!(read_u32(&engine, pointer + 8).unwrap(), 2);
        assert_eq!(engine.read(pointer + 12, 4).unwrap(), [0xaa; 4]);
        assert_eq!(
            invoke(&mut engine, "pthread_mutexattr_settype", pointer, u64::MAX).unwrap(),
            EINVAL
        );
        assert_eq!(read_u32(&engine, pointer).unwrap(), 2);
        engine.write_u64(pointer, 0xabcd_0000_0000_0010).unwrap();
        invoke(&mut engine, "pthread_mutexattr_settype", pointer, 1).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), 0xabcd_0000_0000_0011);
        invoke(&mut engine, "pthread_mutexattr_destroy", pointer, 0).unwrap();
        assert_eq!(engine.read_u64(pointer).unwrap(), u64::MAX);
        assert!(matches!(
            invoke(&mut engine, "pthread_mutex_lock", 1, 0),
            Err(Error::Unicorn(_))
        ));
    }

    #[test]
    fn guest_import_dispatch_occurs_once_and_cleans_up_after_blocking() {
        let (mut engine, mutex) = fixture(0);
        let lock = engine.import_stub("pthread_mutex_lock").unwrap();
        engine.uc.reg_write(RegisterARM64::X19, mutex).unwrap();
        engine.uc.reg_write(RegisterARM64::X20, lock).unwrap();
        let words = [
            0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
            0xaa13_03e0, // mov x0,x19
            0xd63f_0280, // blr x20
            0xd280_00c0,
            0xf2a0_0020, // JNI 1.6
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "mutex-test.so".into(),
            base,
            size: 28,
        };
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.read(mutex, 2).unwrap(), [1, 0]);
        assert!(matches!(
            engine.run_onload(&module),
            Err(Error::ThreadBlocked(_))
        ));
        assert_eq!(read_u32(&engine, mutex).unwrap(), 2);
        invoke(&mut engine, "pthread_mutex_unlock", mutex, 0).unwrap();
        engine.run_onload(&module).unwrap();
    }
}
