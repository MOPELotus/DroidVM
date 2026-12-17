//! Private mappings of immutable regular files injected into the guest.
use super::tests::call;
use crate::{Engine, Error, PAGE};
use std::sync::Arc;
use unicorn_engine::uc_error;

const PRIVATE: u64 = 2;
const RW: u64 = 3;
const SENTINEL: u32 = 71;
const DONTNEED: u64 = 4;

fn fixture() -> (Engine, i32) {
    let mut e = Engine::new().unwrap();
    let mut bytes = vec![0x11; PAGE as usize];
    bytes.resize((2 * PAGE) as usize, 0x22);
    bytes.resize((3 * PAGE) as usize, 0x33);
    bytes.extend_from_slice(b"tail!");
    let fd = e.descriptors.open_regular(0, Arc::from(bytes)).unwrap();
    assert!(e.descriptors.set_snapshot_position(fd, 17));
    (e, fd)
}

fn map_file(e: &mut Engine, name: &str, fd: i32, length: u64) -> u64 {
    let args = [0, length, RW, PRIVATE, fd as u64, PAGE];
    let address = call(e, name, &args, SENTINEL);
    assert_ne!(address, u64::MAX);
    assert_eq!(address % PAGE, 0);
    address
}

#[test]
fn file_offset_and_rounded_page_contents_are_independent_of_the_cursor() {
    let (mut e, fd) = fixture();
    for name in ["mmap", "mmap64"] {
        let base = map_file(&mut e, name, fd, 2 * PAGE + 1);
        assert_eq!(e.read(base, 1).unwrap(), [0x22]);
        assert_eq!(e.read(base + PAGE - 1, 2).unwrap(), [0x22, 0x33]);
        // Only the first byte of this page was requested. All file bytes
        // through EOF must be visible, followed by zeros up to the page end.
        let last = e.read(base + 2 * PAGE, PAGE as usize).unwrap();
        assert_eq!(&last[..5], b"tail!");
        assert!(last[5..].iter().all(|&byte| byte == 0));
        assert_eq!(e.descriptors.snapshot_position(fd), Some(17));
    }
}

#[test]
fn private_writes_and_discard_survive_close_and_descriptor_reuse() {
    let (mut e, fd) = fixture();
    let base = map_file(&mut e, "mmap", fd, 2 * PAGE + 1);
    let other = map_file(&mut e, "mmap64", fd, 1);
    let last = base + 2 * PAGE;
    e.write(base, b"edit").unwrap();
    e.write(last, b"changed").unwrap();
    assert_eq!(e.read(other, 4).unwrap(), [0x22; 4]);
    assert_eq!(
        &e.descriptors.snapshot_at(fd, PAGE).unwrap()[..4],
        &[0x22; 4]
    );
    assert_eq!(e.descriptors.snapshot_position(fd), Some(17));
    assert_eq!(call(&mut e, "close", &[fd as u64], SENTINEL), 0);
    let replacement = Arc::from(vec![0xff; (4 * PAGE) as usize]);
    assert_eq!(e.descriptors.open_regular(0, replacement), Ok(fd));
    assert_eq!(e.read(base, 4).unwrap(), b"edit");
    assert_eq!(e.read(last, 7).unwrap(), b"changed");
    assert_eq!(call(&mut e, "madvise", &[last, 1, DONTNEED], SENTINEL), 0);
    assert_eq!(e.read(last, 7).unwrap(), b"tail!\0\0");
    assert_eq!(e.read(base, 4).unwrap(), b"edit");
    assert_eq!(
        call(&mut e, "madvise", &[base, PAGE, DONTNEED], SENTINEL),
        0
    );
    assert_eq!(e.read(base, 4).unwrap(), [0x22; 4]);
}

#[test]
fn anonymous_reuse_of_an_unmapped_middle_page_drops_only_its_file_backing() {
    let (mut e, fd) = fixture();
    let base = map_file(&mut e, "mmap64", fd, 2 * PAGE + 1);
    let middle = base + PAGE;
    let last = middle + PAGE;
    assert_eq!(e.read(middle, 1).unwrap(), [0x33]);
    assert_eq!(call(&mut e, "munmap", &[middle, PAGE], SENTINEL), 0);
    assert!(matches!(
        e.read(middle, 1),
        Err(Error::Unicorn(uc_error::READ_UNMAPPED))
    ));
    let anonymous = [middle, PAGE, RW, PRIVATE | 0x20, u64::MAX, 0];
    assert_eq!(call(&mut e, "mmap", &anonymous, SENTINEL), middle);
    assert_eq!(e.read(middle, 1).unwrap(), [0]);
    for address in [base, middle, last] {
        e.write(address, b"edit").unwrap();
    }
    assert_eq!(
        call(&mut e, "madvise", &[base, 3 * PAGE, DONTNEED], SENTINEL),
        0
    );
    assert_eq!(e.read(base, 4).unwrap(), [0x22; 4]);
    assert!(e
        .read(middle, PAGE as usize)
        .unwrap()
        .iter()
        .all(|&byte| byte == 0));
    assert_eq!(e.read(last, 5).unwrap(), b"tail!");
}

#[test]
fn read_only_shared_files_never_acquire_write_permission() {
    for flag in [1, 3] {
        let (mut e, fd) = fixture();
        let fd = fd as u64;
        assert_eq!(
            call(&mut e, "mmap", &[0, PAGE, RW, flag, fd, 0], 13),
            u64::MAX
        );
        let base = call(
            &mut e,
            "mmap64",
            &[0, PAGE * 2, 0, flag, fd, PAGE],
            SENTINEL,
        );
        assert_eq!(base, super::BASE);
        assert_eq!(call(&mut e, "close", &[fd], SENTINEL), 0);
        assert_eq!(call(&mut e, "mprotect", &[base, PAGE * 2, 1], SENTINEL), 0);
        assert_eq!(e.read(base + PAGE - 1, 2).unwrap(), [0x22, 0x33]);
        assert_eq!(
            call(&mut e, "mprotect", &[base + PAGE, PAGE, RW], 13),
            u64::MAX
        );
        assert!(matches!(
            e.write(base + PAGE, &[1]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(
            call(&mut e, "madvise", &[base, PAGE * 2, DONTNEED], SENTINEL),
            0
        );
        assert_eq!(e.read(base + PAGE - 1, 2).unwrap(), [0x22, 0x33]);
    }
}

#[test]
fn mprotect_changes_only_the_prefix_before_a_read_only_shared_mapping() {
    let (mut e, fd) = fixture();
    let base = call(
        &mut e,
        "mmap",
        &[0, PAGE, 1, PRIVATE, fd as u64, 0],
        SENTINEL,
    );
    let shared = call(&mut e, "mmap", &[0, PAGE, 1, 1, fd as u64, 0], SENTINEL);
    assert_eq!(shared, base + PAGE);
    assert_eq!(
        call(&mut e, "mprotect", &[base, PAGE * 2, RW], 13),
        u64::MAX
    );
    e.write(base, &[99]).unwrap();
    assert_eq!(e.read(shared, 1).unwrap(), [0x11]);
    assert!(matches!(
        e.write(shared, &[1]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(call(&mut e, "munmap", &[shared, PAGE], SENTINEL), 0);
    assert_eq!(
        call(
            &mut e,
            "mmap",
            &[shared, PAGE, 1, PRIVATE, fd as u64, 0],
            SENTINEL
        ),
        shared
    );
    assert_eq!(call(&mut e, "mprotect", &[base, PAGE * 2, RW], SENTINEL), 0);
}

#[test]
fn invalid_descriptor_overflow_and_unsupported_faults_publish_no_pages() {
    let (mut e, fd) = fixture();
    assert_eq!(
        call(&mut e, "mmap", &[0, PAGE, 1, PRIVATE, 999, 0], 9),
        u64::MAX
    );
    assert_eq!(
        call(
            &mut e,
            "syscall",
            &[222, 0, PAGE, 1, PRIVATE, fd as u64, 1 << 63],
            75
        ),
        u64::MAX
    );
    for (idx, value) in [0, 5 * PAGE, 1, PRIVATE, fd as u64, 0]
        .into_iter()
        .enumerate()
    {
        e.uc.reg_write(crate::reg_x(idx as u32), value).unwrap();
    }
    assert!(
        matches!(e.dispatch_host_import("mmap"),Err(Error::UnsupportedImport(reason)) if reason.contains("SIGBUS"))
    );
    assert!(e.file_pages.is_empty());
    assert_eq!(map_file(&mut e, "mmap", fd, PAGE), super::BASE);
}
