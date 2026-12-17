//! Guest-only `/dev/null` through bionic and `AArch64` SVC.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine};

const OPENAT: u16 = 56;
const CLOSE: u16 = 57;
const PREAD64: u16 = 67;
const LSEEK: u16 = 62;
const READ: u16 = 63;
const WRITE: u16 = 64;
const SENTINEL: u32 = 71;
const BAD_FD: u64 = 999;

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let path = e.alloc_data(16, 8).unwrap();
    e.write(path, b"/dev/null\0").unwrap();
    let buffer = e.alloc_data(24, 8).unwrap();
    e.write(buffer, &[0xcc; 24]).unwrap();
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    (e, path, buffer)
}

#[test]
fn read_write_null_discards_payload_and_never_changes_the_destination() {
    let (mut e, path, out) = fixture();
    let fd = raw(&mut e, OPENAT, [BAD_FD, path, 0x8_0802, 0]);
    assert_eq!(fd, 3);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x8_0802);
    e.write(out, b"payload").unwrap();
    assert_eq!(wrapper(&mut e, "write", &[fd, out, 7]), 7);
    assert_eq!(raw(&mut e, WRITE, [fd, out, 7, 0]), 7);
    assert_eq!(raw(&mut e, WRITE, [fd, out, 0, 0]), 0);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 123, 0]), 0);
    assert_eq!(raw(&mut e, LSEEK, [fd, 42, 2, 0]), 0);
    assert_eq!(wrapper(&mut e, "read", &[fd, out + 8, 16]), 0);
    assert_eq!(raw(&mut e, READ, [fd, out + 8, 16, 0]), 0);
    assert_eq!(wrapper(&mut e, "pread", &[fd, out + 8, 16, 7]), 0);
    assert_eq!(raw(&mut e, PREAD64, [fd, out + 8, 16, 1 << 32]), 0);
    assert_eq!(e.read(out, 7).unwrap(), b"payload");
    assert_eq!(e.read(out + 7, 17).unwrap(), [0xcc; 17]);
    assert_eq!(raw(&mut e, CLOSE, [fd, 0, 0, 0]), 0);
    assert!(e.descriptors.get(3).is_none());
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn read_only_null_rejects_writes_and_negative_positioned_reads() {
    let (mut e, path, out) = fixture();
    let fd = wrapper(&mut e, "open", &[path, 0]);
    assert_eq!(fd, 3);
    assert_eq!(raw(&mut e, READ, [fd, out, 8, 0]), 0);
    assert_eq!(raw(&mut e, WRITE, [fd, out, 8, 0]) as i64, -9);
    assert_eq!(wrapper(&mut e, "write", &[fd, out, 8]), u64::MAX);
    assert_eq!(errno(&e), 9);
    assert_eq!(raw(&mut e, PREAD64, [fd, out, 8, u64::MAX]) as i64, -22);
    assert_eq!(
        wrapper(&mut e, "pread64", &[fd, out, 8, u64::MAX]),
        u64::MAX
    );
    assert_eq!(errno(&e), 22);
    assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
}

#[test]
fn write_only_null_rejects_both_read_paths_instead_of_returning_eof() {
    let (mut e, path, out) = fixture();
    let fd = wrapper(&mut e, "openat", &[BAD_FD, path, 1, 0]);
    assert_eq!(fd, 3);
    assert_eq!(raw(&mut e, WRITE, [fd, out, 24, 0]), 24);
    assert_eq!(raw(&mut e, READ, [fd, out, 8, 0]) as i64, -9);
    assert_eq!(raw(&mut e, PREAD64, [fd, out, 8, 1]) as i64, -9);
    assert_eq!(wrapper(&mut e, "read", &[fd, out, 8]), u64::MAX);
    assert_eq!(errno(&e), 9);
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    assert_eq!(wrapper(&mut e, "pread", &[fd, out, 8, 1]), u64::MAX);
    assert_eq!(errno(&e), 9);
    assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
}

#[test]
fn null_checks_address_arithmetic_without_dereferencing_or_allocating() {
    let (mut e, path, _) = fixture();
    let fd = wrapper(&mut e, "open", &[path, 2]);
    let limit = 1_u64 << 39;
    for op in [READ, WRITE] {
        assert_eq!(raw(&mut e, op, [fd, limit, 0, 0]), 0);
        assert_eq!(raw(&mut e, op, [fd, limit, 1, 0]) as i64, -14);
        assert_eq!(raw(&mut e, op, [fd, u64::MAX, 2, 0]) as i64, -14);
        assert_eq!(raw(&mut e, op, [fd, 0, limit + 1, 0]) as i64, -14);
    }
    assert_eq!(raw(&mut e, WRITE, [fd, 0, 1 << 32, 0]), 0x7fff_f000);
    assert_eq!(raw(&mut e, READ, [fd, 0, 1 << 32, 0]), 0);
    assert_eq!(
        raw(&mut e, PREAD64, [fd, 0, 1, i64::MAX as u64]) as i64,
        -22
    );
    assert_eq!(
        raw(&mut e, PREAD64, [fd, limit, 1, i64::MAX as u64]) as i64,
        -14
    );
}
