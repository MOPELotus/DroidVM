//! Compare bionic access checks with the three-argument arm64 faccessat syscall.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine, Error};
use std::sync::Arc;

const FACCESSAT: u16 = 48;
const BAD_FD: u64 = 999;
const SENTINEL: u32 = 71;

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.mount_read_only(b"/data/test", [(b"sample".to_vec(), Arc::from([]))])
        .unwrap();
    e
}

fn path(e: &mut Engine, name: &[u8]) -> u64 {
    let mut bytes = name.to_vec();
    bytes.push(0);
    let address = e.alloc_data(bytes.len() as u64, 8).unwrap();
    e.write(address, &bytes).unwrap();
    address
}

#[test]
fn mounted_files_are_readable_and_directories_are_also_searchable() {
    let mut e = fixture();
    let file = path(&mut e, b"/data//test/./sample");
    let directory = path(&mut e, b"/data/test");
    for (name, allowed) in [(file, 4_u64), (directory, 5)] {
        for mode in 0..=7 {
            let permitted = mode & !allowed == 0;
            let result = if permitted { 0 } else { u64::MAX };
            let expected_errno = if permitted { SENTINEL } else { 13 };
            clocks::set_errno(&mut e, SENTINEL).unwrap();
            assert_eq!(wrapper(&mut e, "access", &[name, mode]), result);
            assert_eq!(errno(&e), expected_errno);
            clocks::set_errno(&mut e, SENTINEL).unwrap();
            assert_eq!(
                wrapper(&mut e, "faccessat", &[BAD_FD, name, mode, 0]),
                result
            );
            assert_eq!(errno(&e), expected_errno);
            assert_eq!(
                raw(&mut e, FACCESSAT, [BAD_FD, name, mode]) as i64,
                if permitted { 0 } else { -13 }
            );
        }
    }
    assert_eq!(wrapper(&mut e, "open", &[file, 0]), 3);
}

#[test]
fn existence_checks_succeed_even_when_no_descriptor_is_available() {
    let mut e = fixture();
    e.descriptors = droidvm_fs::Descriptors::new(3);
    let name = path(&mut e, b"/data/test/sample");
    assert_eq!(wrapper(&mut e, "open", &[name, 0]), u64::MAX);
    assert_eq!(errno(&e), 24);
    assert_eq!(wrapper(&mut e, "access", &[name, 0]), 0);
    assert_eq!(wrapper(&mut e, "faccessat", &[BAD_FD, name, 0, 0]), 0);
    assert_eq!(raw(&mut e, FACCESSAT, [BAD_FD, name, 0]), 0);
    assert_eq!(errno(&e), 24);
}

#[test]
fn bionic_rejects_flags_but_raw_faccessat_ignores_the_fourth_register() {
    let mut e = fixture();
    let name = path(&mut e, b"/data/test/sample");
    for flags in [1, 0x100, 0x200, 0x1000, u64::MAX] {
        assert_eq!(
            wrapper(&mut e, "faccessat", &[BAD_FD, name, 4, flags]),
            u64::MAX
        );
        assert_eq!(errno(&e), 22);
        assert_eq!(raw(&mut e, FACCESSAT, [BAD_FD, name, 4, flags]), 0);
    }
    assert_eq!(
        wrapper(&mut e, "faccessat", &[BAD_FD, 0, 0, 0x100]),
        u64::MAX
    );
    assert_eq!(errno(&e), 22);
    // A valid mode mixed with an unknown bit also fails before pathname access.
    for mode in [8, 12, u64::MAX] {
        assert_eq!(wrapper(&mut e, "access", &[0, mode]), u64::MAX);
        assert_eq!(errno(&e), 22);
        assert_eq!(
            wrapper(&mut e, "faccessat", &[BAD_FD, 0, mode, 0]),
            u64::MAX
        );
        assert_eq!(errno(&e), 22);
        assert_eq!(raw(&mut e, FACCESSAT, [BAD_FD, 0, mode]) as i64, -22);
    }
}

#[test]
fn access_reports_path_faults_before_checking_requested_permissions() {
    let mut e = fixture();
    for (name, error) in [
        (0, 14_u32),
        (path(&mut e, b""), 2),
        (path(&mut e, b"/data/test/missing"), 2),
        (path(&mut e, b"/data/test/sample/"), 20),
        (path(&mut e, b"/data/test/sample/child"), 20),
        (path(&mut e, &[b'x'; 4096]), 36),
    ] {
        assert_eq!(wrapper(&mut e, "access", &[name, 2]), u64::MAX);
        assert_eq!(errno(&e), error);
        assert_eq!(
            wrapper(&mut e, "faccessat", &[BAD_FD, name, 2, 0]),
            u64::MAX
        );
        assert_eq!(errno(&e), error);
        assert_eq!(
            raw(&mut e, FACCESSAT, [BAD_FD, name, 2]) as i64,
            -i64::from(error)
        );
    }
    let relative = path(&mut e, b"sample");
    for (dir, error) in [(BAD_FD, 9_u32), (0, 20)] {
        assert_eq!(
            wrapper(&mut e, "faccessat", &[dir, relative, 0, 0]),
            u64::MAX
        );
        assert_eq!(errno(&e), error);
        assert_eq!(
            raw(&mut e, FACCESSAT, [dir, relative, 0]) as i64,
            -i64::from(error)
        );
    }
    let unknown = path(&mut e, b"/data/testing/sample");
    e.uc.reg_write(crate::reg_x(0), unknown).unwrap();
    e.uc.reg_write(crate::reg_x(1), 0).unwrap();
    assert!(matches!(
        super::call(&mut e, "access"),
        Err(Error::UnsupportedImport(_))
    ));
}

#[test]
fn regular_mode_checks_apply_to_new_opens_and_never_truncate_on_denial() {
    let mut e = Engine::new().unwrap();
    let name = b"/data/db";
    e.mount_writable(b"/data").unwrap();
    e.seed_writable_file("/data/db", b"old").unwrap();
    let pointer = path(&mut e, name);
    let fd = wrapper(&mut e, "open", &[pointer, 2]);
    let root = e.writable_root(name).unwrap().clone();
    root.set_file_permissions(name, 0o460).unwrap();
    assert_eq!(wrapper(&mut e, "access", &[pointer, 4]), 0);
    assert_eq!(wrapper(&mut e, "access", &[pointer, 2]), u64::MAX);
    assert_eq!(errno(&e), 13);
    for flags in [1, 2, 0x200, 0x241] {
        assert_eq!(wrapper(&mut e, "open", &[pointer, flags]), u64::MAX);
        assert_eq!(errno(&e), 13);
    }
    assert_eq!(root.read(name).unwrap(), b"old");
    assert_eq!(wrapper(&mut e, "write", &[fd, pointer, 1]), 1);
    assert_eq!(root.read(name).unwrap(), b"/ld");
    root.set_file_permissions(name, 0o660).unwrap();
    assert_eq!(wrapper(&mut e, "access", &[pointer, 6]), 0);
    assert_ne!(wrapper(&mut e, "open", &[pointer, 2]), u64::MAX);
}
