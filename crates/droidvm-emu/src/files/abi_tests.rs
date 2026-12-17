// Synthetic AArch64 SVC programs and host-dispatched bionic wrappers use
// one guest-only descriptor table. Never inspect or log random bytes.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine};

const OPENAT: u16 = 56;
const CLOSE: u16 = 57;
const READ: u16 = 63;
const WRITE: u16 = 64;
const SENTINEL: u32 = 71;
const BAD_FD: u64 = 999;

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let path = e.alloc_data(16, 8).unwrap();
    e.write(path, b"/dev/urandom\0").unwrap();
    let buffer = e.alloc_data(24, 8).unwrap();
    e.write(buffer, &[0xcc; 24]).unwrap();
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    (e, path, buffer)
}

#[test]
fn raw_and_wrapped_descriptors_share_the_same_slot_and_lifetime() {
    let (mut e, path, out) = fixture();
    // An absolute pathname ignores dirfd, even when the descriptor is invalid.
    let fd = raw(&mut e, OPENAT, [BAD_FD, path, 0x8_0800]);
    assert_eq!(fd, 3);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x8_0800);
    assert_eq!(wrapper(&mut e, "syscall", &[63, fd, out + 4, 8]), 8);
    assert_eq!(wrapper(&mut e, "close", &[fd]), 0);
    assert_eq!(raw(&mut e, READ, [fd, out, 1]) as i64, -9);
    assert_eq!(wrapper(&mut e, "open64", &[path, 0]), fd);
    assert_eq!(raw(&mut e, READ, [fd, out + 12, 8]), 8);
    assert_eq!(wrapper(&mut e, "syscall", &[57, fd]), 0);
    assert_eq!(wrapper(&mut e, "syscall", &[56, BAD_FD, path, 0, 0]), fd);
    assert_eq!(wrapper(&mut e, "read", &[fd, out + 4, 8]), 8);
    assert_eq!(raw(&mut e, CLOSE, [fd, 0, 0]), 0);
    assert_eq!(raw(&mut e, CLOSE, [fd, 0, 0]) as i64, -9);
    assert_eq!(e.read(out, 4).unwrap(), [0xcc; 4]);
    assert_eq!(e.read(out + 20, 4).unwrap(), [0xcc; 4]);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn relative_names_require_a_directory_and_absolute_names_ignore_it() {
    let (mut e, path, _) = fixture();
    let relative = path + 5; // urandom
    for name in ["openat", "openat64"] {
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        let fd = wrapper(&mut e, name, &[BAD_FD, path, 0, 0]);
        assert_eq!(fd, 3);
        assert_eq!(errno(&e), SENTINEL);
        for (dir, code) in [(BAD_FD, 9_u32), (fd, 20)] {
            assert_eq!(
                raw(&mut e, OPENAT, [dir, relative, 0]) as i64,
                -i64::from(code)
            );
            assert_eq!(wrapper(&mut e, name, &[dir, relative, 0, 0]), u64::MAX);
            assert_eq!(errno(&e), code);
        }
        assert_eq!(raw(&mut e, CLOSE, [fd, 0, 0]), 0);
    }
}

#[test]
fn raw_faults_preserve_errno_and_wrappers_translate_the_same_errors() {
    let (mut e, path, _) = fixture();
    let fd = wrapper(&mut e, "open", &[path, 0]);
    assert_eq!(fd, 3);
    assert_eq!(raw(&mut e, OPENAT, [BAD_FD, 0, 0]) as i64, -14);
    assert_eq!(raw(&mut e, READ, [fd, 0, 1]) as i64, -14);
    assert_eq!(raw(&mut e, WRITE, [1, 0, 1]) as i64, -14);
    assert_eq!(raw(&mut e, WRITE, [fd, path, 1]) as i64, -9);
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(wrapper(&mut e, "syscall", &[63, fd, 0, 1]), u64::MAX);
    assert_eq!(errno(&e), 14);
    assert_eq!(wrapper(&mut e, "syscall", &[64, fd, path, 1]), u64::MAX);
    assert_eq!(errno(&e), 9);
}

#[test]
fn captured_output_reuses_a_closed_standard_descriptor_as_read_only() {
    let (mut e, path, out) = fixture();
    e.write(out, b"test").unwrap();
    assert_eq!(raw(&mut e, WRITE, [1, out, 4]), 4);
    assert_eq!(wrapper(&mut e, "syscall", &[64, 2, out, 3]), 3);
    assert_eq!(wrapper(&mut e, "write", &[1, out, 2]), 2);
    assert_eq!(raw(&mut e, CLOSE, [1, 0, 0]), 0);
    assert_eq!(wrapper(&mut e, "openat", &[BAD_FD, path, 0, 0]), 1);
    assert_eq!(raw(&mut e, WRITE, [1, out, 4]) as i64, -9);
    assert_eq!(raw(&mut e, READ, [1, out, 1]), 1);
    assert_eq!(errno(&e), SENTINEL);
}
