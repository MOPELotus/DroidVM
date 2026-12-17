//! Android 16 bionic cleanup handlers, from `libc/include/pthread.h` and
//! `libc/bionic/pthread_exit.cpp`. Nodes belong to the caller's guest stack.
use crate::{tls, Engine, Error};

const PUSH: &str = "__pthread_cleanup_push";
const POP: &str = "__pthread_cleanup_pop";
const CLEANUP_STACK: u64 = 88;
const ROUTINE: u64 = 8;
const ARGUMENT: u64 = 16;

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, PUSH | POP)
}

fn field(base: u64, offset: u64) -> Result<u64, Error> {
    base.checked_add(offset)
        .ok_or_else(|| Error::Allocation("pthread cleanup field address overflow".into()))
}

// Both pop and thread exit unlink the supplied node before looking up the
// callback. The guest may reuse the node or push another one in the callback.
fn pop(e: &mut Engine, head: u64, node: u64, execute: bool) -> Result<Option<(u64, u64)>, Error> {
    let previous = e.read_u64(node)?;
    e.write_u64(head, previous)?;
    if !execute {
        return Ok(None);
    }
    let routine = e.read_u64(field(node, ROUTINE)?)?;
    let argument = e.read_u64(field(node, ARGUMENT)?)?;
    Ok(Some((routine, argument)))
}

/// Both imports return void. A requested callback tail-calls the guest routine
/// with the original link register. No guest code runs under this host borrow.
pub(crate) fn call(e: &mut Engine, name: &str) -> Result<Option<(u64, u64)>, Error> {
    match name {
        PUSH => {
            let record = tls::current_thread(e)?;
            let node = e.reg(0)?;
            // Preserve the individual store order, including faults between fields.
            e.write_u64(field(node, ROUTINE)?, e.reg(1)?)?;
            e.write_u64(field(node, ARGUMENT)?, e.reg(2)?)?;
            let head = field(record, CLEANUP_STACK)?;
            e.write_u64(node, e.read_u64(head)?)?;
            e.write_u64(head, node)?;
            Ok(None)
        }
        POP => {
            let head = field(tls::current_thread(e)?, CLEANUP_STACK)?;
            let node = e.reg(0)?;
            let execute = e.reg(1)? as u32 != 0;
            pop(e, head, node, execute)
        }
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

/// Obtain one pending handler for thread exit. Read the live head on each return.
pub(crate) fn next(e: &mut Engine) -> Result<Option<(u64, u64)>, Error> {
    let head = field(tls::current_thread(e)?, CLEANUP_STACK)?;
    let node = e.read_u64(head)?;
    if node == 0 {
        return Ok(None);
    }
    pop(e, head, node, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RegisterARM64, PAGE};
    use unicorn_engine::{uc_error, unicorn_const::Prot};

    fn invoke(
        e: &mut Engine,
        name: &str,
        node: u64,
        second: u64,
        arg: u64,
    ) -> Result<Option<(u64, u64)>, Error> {
        e.uc.reg_write(RegisterARM64::X0, node)?;
        e.uc.reg_write(RegisterARM64::X1, second)?;
        e.uc.reg_write(RegisterARM64::X2, arg)?;
        call(e, name)
    }

    #[test]
    fn native_layout_and_pop_preserve_caller_storage_and_link_register() {
        let mut e = Engine::new().unwrap();
        let record = tls::current_thread(&e).unwrap();
        let base = e.alloc_data(64, 8).unwrap();
        e.write(base, &[0xcc; 64]).unwrap();
        let first = base + 8;
        let second = first + 24;
        let routine = 0x1234_5678_abc0_1000;
        e.uc.reg_write(RegisterARM64::X30, 0x1234).unwrap();
        assert_eq!(invoke(&mut e, PUSH, first, 1, 2).unwrap(), None);
        assert_eq!(
            invoke(&mut e, PUSH, second, routine, u64::MAX).unwrap(),
            None
        );
        assert_eq!(e.read_u64(record + 88).unwrap(), second);
        let before = e.read(base, 64).unwrap();
        let expected = [
            0xcccc_cccc_cccc_cccc,
            0,
            1,
            2,
            first,
            routine,
            u64::MAX,
            0xcccc_cccc_cccc_cccc,
        ];
        for (bytes, value) in before.chunks_exact(8).zip(expected) {
            assert_eq!(bytes, value.to_le_bytes());
        }
        assert_eq!(
            invoke(&mut e, POP, second, 0x8000_0000, 0).unwrap(),
            Some((routine, u64::MAX))
        );
        assert_eq!(e.read_u64(record + 88).unwrap(), first);
        assert_eq!(e.uc.reg_read(RegisterARM64::X30).unwrap(), 0x1234);
        assert_eq!(invoke(&mut e, POP, first, 1 << 32, 0).unwrap(), None);
        assert_eq!(e.read_u64(record + 88).unwrap(), 0);
        assert_eq!(e.read(base, 64).unwrap(), before);
    }

    #[test]
    fn exit_reloads_the_thread_head_after_callbacks_and_observes_new_pushes() {
        let mut e = Engine::new().unwrap();
        let a = e.alloc_data(48, 8).unwrap();
        let b = a + 24;
        assert_eq!(invoke(&mut e, PUSH, a, 1, 2).unwrap(), None);
        assert_eq!(invoke(&mut e, PUSH, b, 3, 4).unwrap(), None);
        assert_eq!(next(&mut e).unwrap(), Some((3, 4)));
        // The callback reuses its unlinked node and replaces its argument.
        assert_eq!(invoke(&mut e, PUSH, b, 5, 6).unwrap(), None);
        e.write_u64(b + 16, 7).unwrap();
        tls::install_test_context(&mut e, 2);
        assert_eq!(next(&mut e).unwrap(), None);
        e.current_tid = 1;
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, crate::TLS_BASE)
            .unwrap();
        assert_eq!(next(&mut e).unwrap(), Some((5, 7)));
        assert_eq!(next(&mut e).unwrap(), Some((1, 2)));
        assert_eq!(next(&mut e).unwrap(), None);
    }

    #[test]
    fn push_writes_routine_before_argument_but_does_not_publish_a_partial_node() {
        let mut e = Engine::new().unwrap();
        let head = tls::current_thread(&e).unwrap() + 88;
        let first = e.alloc_data(24, 8).unwrap();
        assert_eq!(invoke(&mut e, PUSH, first, 1, 2).unwrap(), None);
        let page = 0x7900_0000;
        e.uc.mem_map(page, PAGE, Prot::READ | Prot::WRITE).unwrap();
        let node = page + PAGE - 16;
        e.write_u64(node, 0xfeed).unwrap();
        assert!(matches!(
            invoke(&mut e, PUSH, node, 3, 4),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
        assert_eq!(e.read_u64(node + 8).unwrap(), 3);
        assert_eq!(e.read_u64(node).unwrap(), 0xfeed);
        assert_eq!(e.read_u64(head).unwrap(), first);
        assert!(matches!(
            invoke(&mut e, PUSH, u64::MAX - 7, 0, 0),
            Err(Error::Allocation(_))
        ));
        assert_eq!(next(&mut e).unwrap(), Some((1, 2)));
    }

    #[test]
    fn pop_unlinks_before_a_callback_read_fault_and_skips_unused_fields() {
        let mut e = Engine::new().unwrap();
        let head = tls::current_thread(&e).unwrap() + 88;
        let page = 0x7900_0000;
        e.uc.mem_map(page, PAGE, Prot::READ | Prot::WRITE).unwrap();
        let node = page + PAGE - 8;
        e.write_u64(node, 0x1234).unwrap();
        e.uc.mem_protect(page, PAGE, Prot::READ).unwrap();
        e.write_u64(head, node).unwrap();
        assert_eq!(invoke(&mut e, POP, node, 0, 0).unwrap(), None);
        assert_eq!(e.read_u64(head).unwrap(), 0x1234);
        e.write_u64(head, node).unwrap();
        assert!(matches!(
            next(&mut e),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        assert_eq!(e.read_u64(head).unwrap(), 0x1234);
        assert_eq!(e.read_u64(node).unwrap(), 0x1234);
    }

    #[test]
    fn only_the_underlying_imports_are_callable_and_null_is_not_an_empty_handler() {
        let mut e = Engine::new().unwrap();
        assert!(supports(PUSH) && supports(POP));
        for name in ["pthread_cleanup_push", "pthread_cleanup_pop"] {
            assert!(!supports(name));
            assert!(matches!(
                call(&mut e, name),
                Err(Error::UnsupportedImport(_))
            ));
        }
        let node = e.alloc_data(24, 8).unwrap();
        assert_eq!(invoke(&mut e, PUSH, node, 0, 0).unwrap(), None);
        assert_eq!(next(&mut e).unwrap(), Some((0, 0)));
        assert_eq!(next(&mut e).unwrap(), None);
    }
}
