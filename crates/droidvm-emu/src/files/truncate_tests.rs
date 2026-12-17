//! Linux `AArch64` syscall 46 and both bionic LP64 aliases.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine};
use droidvm_fs::{MAX_WRITABLE_FILE, MAX_WRITABLE_TOTAL};

const FILE: &str = "/data/databases/app.db";
const SENTINEL: u32 = 71;
const HIGH: u64 = 0xdead_beef_0000_0000;
fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.mount_writable(b"/data/databases").unwrap();
    e.seed_writable_file(FILE, b"abcdef").unwrap();
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    e
}

fn open(e: &mut Engine, flags: u32) -> u64 {
    super::open_path(e, FILE.as_bytes(), flags)
        .unwrap()
        .unwrap() as u64
}

#[test]
fn aliases_and_reopens_observe_the_same_size_and_keep_independent_positions() {
    let mut e = fixture();
    let fd = open(&mut e, 2);
    let alias = wrapper(&mut e, "dup", &[fd]);
    let reader = open(&mut e, 0);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 5, 0]), 5);
    assert_eq!(wrapper(&mut e, "lseek", &[reader, 1, 0]), 1);
    assert_eq!(wrapper(&mut e, "ftruncate", &[HIGH | fd, 2]), 0);
    assert_eq!(e.writable_file_bytes(FILE).unwrap(), b"ab");
    let buf = e.alloc_data(8, 8).unwrap();
    assert_eq!(wrapper(&mut e, "read", &[fd, buf, 1]), 0);
    assert_eq!(raw(&mut e, 46, [HIGH | alias, 7]), 0);
    assert_eq!(wrapper(&mut e, "lseek64", &[fd, 0, 1]), 5);
    assert_eq!(wrapper(&mut e, "lseek64", &[reader, 0, 1]), 1);
    assert_eq!(wrapper(&mut e, "read", &[reader, buf, 8]), 6);
    assert_eq!(e.read(buf, 6).unwrap(), b"b\0\0\0\0\0");
    assert_eq!(wrapper(&mut e, "ftruncate64", &[alias, 0]), 0);
    assert_eq!(wrapper(&mut e, "syscall", &[46, fd, 2]), 0);
    assert_eq!(e.writable_file_bytes(FILE).unwrap(), [0, 0]);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 0, 1]), 5);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn signed_length_has_priority_and_invalid_descriptors_differ_from_read_only_files() {
    let mut e = fixture();
    let fd = open(&mut e, 2);
    let ro = open(&mut e, 0);
    let immutable = e
        .descriptors
        .open_regular(0, b"abc".as_slice().into())
        .unwrap() as u64;
    let null = e.descriptors.open_null(2).unwrap() as u64;
    let directory = e.descriptors.open_fd_directory(0).unwrap() as u64;
    for bad in [ro, immutable, null, directory, 1] {
        assert_eq!(raw(&mut e, 46, [bad, 0]) as i64, -22);
    }
    assert_eq!(wrapper(&mut e, "close", &[fd]), 0);
    assert_eq!(raw(&mut e, 46, [fd, u64::MAX]) as i64, -22);
    assert_eq!(raw(&mut e, 46, [fd, 3]) as i64, -9);
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(wrapper(&mut e, "ftruncate64", &[fd, 3]), u64::MAX);
    assert_eq!(errno(&e), 9);
    assert_eq!(wrapper(&mut e, "syscall", &[46, ro, 0]), u64::MAX);
    assert_eq!(errno(&e), 22);
    assert_eq!(e.writable_file_bytes(FILE).unwrap(), b"abcdef");
}

#[test]
fn append_is_allowed_and_unlink_does_not_retarget_an_open_descriptor() {
    let mut e = fixture();
    let writer = open(&mut e, 0x401);
    let reader = open(&mut e, 0);
    let root = e.writable_root(FILE.as_bytes()).unwrap().clone();
    root.unlink(FILE.as_bytes()).unwrap();
    root.create(FILE.as_bytes(), b"new".to_vec()).unwrap();
    assert_eq!(wrapper(&mut e, "ftruncate64", &[writer, 3]), 0);
    let buf = e.alloc_data(8, 8).unwrap();
    e.write(buf, b"!").unwrap();
    assert_eq!(wrapper(&mut e, "write", &[writer, buf, 1]), 1);
    assert_eq!(wrapper(&mut e, "read", &[reader, buf, 8]), 4);
    assert_eq!(e.read(buf, 4).unwrap(), b"abc!");
    assert_eq!(root.read(FILE.as_bytes()).unwrap(), b"new");
}

#[test]
fn wide_lengths_and_root_quota_fail_without_mutating_bytes_or_offset() {
    let mut e = fixture();
    let fd = open(&mut e, 2);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 4, 0]), 4);
    for length in [MAX_WRITABLE_FILE as u64 + 1, 0x1_0000_0002, i64::MAX as u64] {
        assert_eq!(raw(&mut e, 46, [fd, length]) as i64, -27);
        assert_eq!(wrapper(&mut e, "ftruncate", &[fd, length]), u64::MAX);
        assert_eq!(errno(&e), 27);
    }
    let root = e.writable_root(FILE.as_bytes()).unwrap().clone();
    for i in 0..MAX_WRITABLE_TOTAL / MAX_WRITABLE_FILE {
        let length = if i == 0 {
            MAX_WRITABLE_FILE - 6
        } else {
            MAX_WRITABLE_FILE
        };
        root.create(format!("/data/databases/{i}").as_bytes(), vec![0; length])
            .unwrap();
    }
    assert_eq!(wrapper(&mut e, "ftruncate64", &[fd, 7]), u64::MAX);
    assert_eq!(errno(&e), 28);
    assert_eq!(e.writable_file_bytes(FILE).unwrap(), b"abcdef");
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 4);
    assert_eq!(raw(&mut e, 46, [fd, 1]), 0);
    assert_eq!(raw(&mut e, 46, [fd, 6]), 0);
    assert_eq!(e.writable_file_bytes(FILE).unwrap(), b"a\0\0\0\0\0");
}
