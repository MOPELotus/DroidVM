//! Guest descriptor controls through bionic and `AArch64` SVC 29.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine, PAGE};

const FIONBIO: u64 = 0x5421;
const FIOCLEX: u64 = 0x5451;
const FIONCLEX: u64 = 0x5450;
const F_GETFD: u64 = 1;
const F_GETFL: u64 = 3;
const F_SETFL: u64 = 4;
const O_APPEND: u64 = 0x400;
const O_NONBLOCK: u64 = 0x800;
const SENTINEL: u32 = 71;
const EBADF: u32 = 9;
const EFAULT: u32 = 14;

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_null(2).unwrap() as u64;
    let alias = wrapper(&mut e, "dup", &[fd]);
    assert_eq!(alias, 4);
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    (e, fd, alias)
}

fn page_boundary(e: &mut Engine) -> u64 {
    let base = wrapper(e, "mmap", &[0, 2 * PAGE, 3, 0x22, u64::MAX, 0]);
    assert_ne!(base, u64::MAX);
    let boundary = base + PAGE;
    assert_eq!(wrapper(e, "mprotect", &[boundary, PAGE, 0]), 0);
    boundary
}

#[test]
fn fionbio_reads_exactly_one_signed_int_and_shares_only_nonblocking_changes() {
    let (mut e, fd, alias) = fixture();
    let arg = page_boundary(&mut e) - 4;
    let original = wrapper(&mut e, "fcntl", &[fd, F_GETFL]) | O_APPEND;
    assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_SETFL, original]), 0);
    assert_eq!(wrapper(&mut e, "ioctl", &[fd, FIOCLEX, 0]), 0);
    e.write(arg, &i32::MIN.to_le_bytes()).unwrap();
    assert_eq!(raw(&mut e, 29, [alias, FIONBIO, arg, 0]), 0);
    assert_eq!(e.read(arg, 4).unwrap(), i32::MIN.to_le_bytes());
    assert_eq!(
        wrapper(&mut e, "fcntl", &[fd, F_GETFL]),
        original | O_NONBLOCK
    );
    e.write_u32(arg, 0).unwrap();
    assert_eq!(wrapper(&mut e, "syscall", &[29, fd, FIONBIO, arg]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFL]), original);
    e.write_u32(arg, 2).unwrap();
    assert_eq!(wrapper(&mut e, "ioctl", &[fd, FIONBIO, arg]), 0);
    assert_eq!(
        wrapper(&mut e, "fcntl", &[alias, F_GETFL]),
        original | O_NONBLOCK
    );
    assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_GETFD]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFD]), 0);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn close_on_exec_commands_ignore_the_pointer_and_affect_one_descriptor() {
    let (mut e, fd, alias) = fixture();
    let original = wrapper(&mut e, "fcntl", &[fd, F_GETFL]);
    assert_eq!(
        raw(
            &mut e,
            29,
            [fd | (1 << 40), FIOCLEX | (1 << 40), u64::MAX, 0]
        ),
        0
    );
    assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_GETFD]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFD]), 0);
    assert_eq!(wrapper(&mut e, "syscall", &[29, alias, FIOCLEX, 0]), 0);
    assert_eq!(wrapper(&mut e, "ioctl", &[fd, FIONCLEX, 0]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFD]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_GETFD]), 0);
    assert_eq!(raw(&mut e, 29, [alias, FIONCLEX, u64::MAX, 0]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFD]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_GETFL]), original);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn invalid_descriptor_precedes_argument_fault_and_failed_reads_leave_flags_intact() {
    let (mut e, fd, alias) = fixture();
    let partial = page_boundary(&mut e) - 3;
    e.write(partial, &[1, 0, 0]).unwrap();
    let flags = wrapper(&mut e, "fcntl", &[fd, F_GETFL]);
    assert_eq!(wrapper(&mut e, "close", &[alias]), 0);
    for (source, command, ptr, code) in [
        (fd, FIONBIO, 0, EFAULT),
        (fd, FIONBIO, partial, EFAULT),
        (alias, FIONBIO, 0, EBADF),
        (alias, FIOCLEX, 0, EBADF),
        (alias, FIONCLEX, 0, EBADF),
    ] {
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        assert_eq!(
            raw(&mut e, 29, [source, command, ptr, 0]) as i64,
            -i64::from(code)
        );
        assert_eq!(wrapper(&mut e, "ioctl", &[source, command, ptr]), u64::MAX);
        assert_eq!(errno(&e), code);
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        assert_eq!(
            wrapper(&mut e, "syscall", &[29, source, command, ptr]),
            u64::MAX
        );
        assert_eq!(errno(&e), code);
        assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_GETFL]), flags);
    }
}
