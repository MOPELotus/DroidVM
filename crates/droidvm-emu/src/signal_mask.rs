//! Bionic `pthread_sigmask` and `pthread_sigmask64` for Android 16 LP64.
//! See `bionic/{signal,sigprocmask}.cpp`, `platform/bionic/reserved_signals.h`
//! and Linux `kernel/signal.c`. Guest state only. Delivery and ART sigchain
//! interception are separate from this libc-level interface.

use crate::{tls, Engine, Error};
use std::collections::HashMap;
use unicorn_engine::uc_error;

const SIG_BLOCK: u32 = 0;
const SIG_UNBLOCK: u32 = 1;
const SIG_SETMASK: u32 = 2;
const EINVAL: u64 = 22;
const EFAULT: u64 = 14;
const UNMASKABLE: u64 = (1 << (9 - 1)) | (1 << (19 - 1)); // SIGKILL, SIGSTOP
const TIMER: u64 = 1 << (32 - 1);
const OTHER_RESERVED: u64 = 0x1ff << (33 - 1); // signals 33 through 41

#[derive(Default)]
pub(crate) struct Store {
    masks: HashMap<u32, u64>,
}

impl Store {
    pub(crate) fn get(&self, tid: u32) -> u64 {
        self.masks.get(&tid).copied().unwrap_or_default()
    }

    // Internal thread startup restores a raw kernel mask. Reserved-signal
    // filtering belongs only at the public libc boundary.
    pub(crate) fn set(&mut self, tid: u32, mask: u64) {
        let mask = mask & !UNMASKABLE;
        if mask == 0 {
            self.remove(tid);
        } else {
            self.masks.insert(tid, mask);
        }
    }

    pub(crate) fn remove(&mut self, tid: u32) {
        self.masks.remove(&tid);
    }
}

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "pthread_sigmask" | "pthread_sigmask64")
}

pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    if !supports(name) {
        return Err(Error::UnsupportedImport(name.into()));
    }
    let how = e.reg(0)? as u32;
    let new_set = e.reg(1)?;
    let old_set = e.reg(2)?;
    let previous = e.signal_masks.get(e.current_tid);

    if new_set != 0 {
        if !matches!(how, SIG_BLOCK | SIG_UNBLOCK | SIG_SETMASK) {
            return e.set_ret(EINVAL);
        }
        // Bionic dereferences the input in user space before entering the
        // kernel. A bad input is a guest fault, unlike a bad output.
        let requested = e.read_u64(new_set)?;
        let blocked = (requested | TIMER) & !OTHER_RESERVED;
        let next = match how {
            SIG_BLOCK => previous | blocked,
            SIG_UNBLOCK => previous & !((requested & !TIMER) | OTHER_RESERVED),
            SIG_SETMASK => blocked,
            _ => unreachable!(),
        };
        e.signal_masks.set(e.current_tid, next);
    }

    if old_set != 0 {
        // rt_sigprocmask applies the change before copy_to_user. A failed
        // output store leaves the new mask in effect. ErrnoRestorer also
        // preserves errno if the destination overlaps that TLS cell.
        if old_set.checked_add(8).is_none() {
            return e.set_ret(EFAULT);
        }
        let errno = tls::errno_address(e)?;
        let saved = e.read(errno, 4)?;
        match e.write_u64(old_set, previous) {
            Ok(()) => e.write(errno, &saved)?,
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED | uc_error::WRITE_PROT)) => {
                return e.set_ret(EFAULT);
            }
            Err(error) => return Err(error),
        }
    }
    e.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clocks, RegisterARM64, PAGE};
    use unicorn_engine::unicorn_const::Prot;

    fn invoke(e: &mut Engine, name: &str, how: u64, set: u64, old: u64) -> Result<u64, Error> {
        e.uc.reg_write(RegisterARM64::X0, how)?;
        e.uc.reg_write(RegisterARM64::X1, set)?;
        e.uc.reg_write(RegisterARM64::X2, old)?;
        call(e, name)?;
        e.reg(0)
    }

    #[test]
    fn lp64_aliases_filter_reserved_and_unmaskable_bits_in_the_operand() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(16, 8).unwrap();
        e.write_u64(p, u64::MAX).unwrap();
        e.write_u64(p + 8, 0xabc).unwrap();
        // Both pointers can alias. SIG_SETMASK reads only W0.
        assert_eq!(
            invoke(&mut e, "pthread_sigmask64", 0x1_0000_0002, p, p).unwrap(),
            0
        );
        assert_eq!(e.read_u64(p).unwrap(), 0);
        assert_eq!(e.read_u64(p + 8).unwrap(), 0xabc);
        let full = !((0x1ff_u64 << 32) | 0x4_0100);
        assert_eq!(e.signal_masks.get(1), full);
        e.write_u64(p, u64::MAX).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask", 1, p, p).unwrap(), 0);
        assert_eq!(e.read_u64(p).unwrap(), full);
        assert_eq!(e.signal_masks.get(1), 1 << 31);

        // An internal mask may already include a signal reserved by libc.
        // SIG_BLOCK cannot unblock it. SIG_UNBLOCK must clear it.
        e.signal_masks.set(1, 1 << 40);
        e.write_u64(p, 1 << 63).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask", 0, p, 0).unwrap(), 0);
        assert_eq!(e.signal_masks.get(1), (1 << 40) | (1 << 63) | TIMER);
        e.write_u64(p, 0).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask64", 1, p, 0).unwrap(), 0);
        assert_eq!(e.signal_masks.get(1), (1 << 63) | TIMER);
    }

    #[test]
    fn query_ignores_how_and_invalid_how_precedes_input_load() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(8, 8).unwrap();
        e.signal_masks.set(1, 0x201);
        clocks::set_errno(&mut e, 77).unwrap();
        assert_eq!(
            invoke(&mut e, "pthread_sigmask64", u64::MAX, 0, p).unwrap(),
            0
        );
        assert_eq!(e.read_u64(p).unwrap(), 0x201);
        assert_eq!(invoke(&mut e, "pthread_sigmask", 3, 0, 0).unwrap(), 0);
        e.write_u64(p, 7).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask", 3, 1, p).unwrap(), EINVAL);
        assert_eq!(e.read_u64(p).unwrap(), 7);
        assert!(matches!(
            invoke(&mut e, "pthread_sigmask", 0, 1, p),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        assert_eq!(e.signal_masks.get(1), 0x201);
        let errno = tls::errno_address(&e).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask", 0, 0, errno).unwrap(), 0);
        assert_eq!(e.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }

    #[test]
    fn fault_writing_old_mask_does_not_revert_change_or_set_errno() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(8, 8).unwrap();
        clocks::set_errno(&mut e, 99).unwrap();
        let ro = 0x8100_0000;
        e.uc.mem_map(ro, PAGE, Prot::READ).unwrap();
        for (bad, mask) in [(ro, 1), (1, 2), (u64::MAX, 4)] {
            e.write_u64(p, mask).unwrap();
            assert_eq!(
                invoke(&mut e, "pthread_sigmask64", 2, p, bad).unwrap(),
                EFAULT
            );
            assert_eq!(e.signal_masks.get(1), mask | TIMER);
            assert_eq!(
                e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
                99_u32.to_le_bytes()
            );
        }
    }

    #[test]
    fn inherited_kernel_mask_is_copied_per_tid_and_discarded_on_exit() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(8, 8).unwrap();
        e.signal_masks.set(1, 0x4_0100 | 2);
        assert_eq!(e.signal_masks.get(1), 2);
        e.signal_masks.set(2, e.signal_masks.get(1));
        tls::install_test_context(&mut e, 2);
        e.write_u64(p, 4).unwrap();
        assert_eq!(invoke(&mut e, "pthread_sigmask", 2, p, p).unwrap(), 0);
        assert_eq!(e.read_u64(p).unwrap(), 2);
        assert_eq!(e.signal_masks.get(1), 2);
        assert_eq!(e.signal_masks.get(2), TIMER | 4);
        e.signal_masks.remove(2);
        assert_eq!(e.signal_masks.get(2), 0);
    }
}
