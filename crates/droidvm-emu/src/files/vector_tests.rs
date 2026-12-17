//! Android arm64 LP64 iovec import and the guest null device.
use super::test_support::{errno, raw, wrapper};
use crate::{clocks, Engine, PAGE};

const READV: u16 = 65;
const WRITEV: u16 = 66;
const LIMIT: u64 = 1 << 39;
const MAX_RW_COUNT: u64 = i32::MAX as u64 & !(PAGE - 1);
const EBADF: i64 = -9;
const EFAULT: i64 = -14;
const EINVAL: i64 = -22;
const SENTINEL: u32 = 71;

fn table(e: &mut Engine, entries: &[(u64, u64)]) -> u64 {
    let address = e.alloc_data(entries.len() as u64 * 16, 8).unwrap();
    for (index, &(base, length)) in entries.iter().enumerate() {
        let entry = address + index as u64 * 16;
        e.write_u64(entry, base).unwrap();
        e.write_u64(entry + 8, length).unwrap();
    }
    address
}

fn check(e: &mut Engine, nr: u16, args: [u64; 3], expected: i64) {
    let name = if nr == READV { "readv" } else { "writev" };
    clocks::set_errno(e, SENTINEL).unwrap();
    assert_eq!(raw(e, nr, args) as i64, expected);
    let [fd, ptr, count] = args;
    for (entry, values) in [
        (name, &args[..]),
        ("syscall", &[u64::from(nr), fd, ptr, count][..]),
    ] {
        clocks::set_errno(e, SENTINEL).unwrap();
        let result = wrapper(e, entry, values);
        if expected < 0 {
            assert_eq!(result, u64::MAX);
            assert_eq!(errno(e), (-expected) as u32);
        } else {
            assert_eq!(result, expected as u64);
            assert_eq!(errno(e), SENTINEL);
        }
    }
}

#[test]
fn descriptor_and_access_mode_precede_vector_count_and_table_access() {
    let mut e = Engine::new().unwrap();
    let ro = e.descriptors.open_null(0).unwrap() as u64;
    let wo = e.descriptors.open_null(1).unwrap() as u64;
    for (nr, good, wrong) in [(READV, ro, wo), (WRITEV, wo, ro)] {
        for bad in [wrong, u64::MAX] {
            check(&mut e, nr, [bad, 0, 1025], EBADF);
            check(&mut e, nr, [bad, 0, 1], EBADF);
        }
        check(&mut e, nr, [good, 0, 0], 0);
        check(&mut e, nr, [good, 0, 1025], EINVAL);
        check(&mut e, nr, [good, 0, 1], EFAULT);
    }
}

#[test]
fn null_imports_up_to_1024_vectors_without_touching_data_pages() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_null(2).unwrap() as u64;
    let mut entries = vec![(0, 0); 1024];
    entries[0] = (0, 3);
    entries[1023] = (LIMIT - 5, 5);
    let ptr = table(&mut e, &entries);
    check(&mut e, READV, [fd, ptr, 1024], 0);
    check(&mut e, WRITEV, [fd, ptr, 1024], 8);
}

#[test]
fn only_single_vector_import_clamps_before_checking_the_user_range() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_null(2).unwrap() as u64;
    let ptr = table(&mut e, &[(LIMIT - MAX_RW_COUNT, MAX_RW_COUNT + 1), (0, 0)]);
    let capped = table(&mut e, &[(0, MAX_RW_COUNT - 1), (0, 2)]);
    let past_cap = table(&mut e, &[(0, MAX_RW_COUNT), (LIMIT, 1)]);
    for (nr, success) in [(READV, 0), (WRITEV, MAX_RW_COUNT as i64)] {
        check(&mut e, nr, [fd, ptr, 1], success);
        check(&mut e, nr, [fd, ptr, 2], EFAULT);
        check(&mut e, nr, [fd, capped, 2], success);
        check(&mut e, nr, [fd, past_cap, 2], EFAULT);
    }
}

#[test]
fn signed_length_validation_precedes_data_range_checks_for_the_whole_table() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_null(2).unwrap() as u64;
    let ptr = table(&mut e, &[(LIMIT, 1), (0, 1 << 63)]);
    for nr in [READV, WRITEV] {
        check(&mut e, nr, [fd, ptr, 1], EFAULT);
        check(&mut e, nr, [fd, ptr + 16, 1], EINVAL);
        check(&mut e, nr, [fd, ptr, 2], EINVAL);
    }
}

#[test]
fn snapshot_readv_shares_the_duplicate_cursor_and_stops_inside_the_last_segment() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_snapshot(0, b"abcdef".to_vec()).unwrap() as u64;
    let alias = wrapper(&mut e, "dup", &[fd]);
    let out = e.alloc_data(12, 8).unwrap();
    e.write(out, &[0xcc; 12]).unwrap();
    let vectors = table(&mut e, &[(out + 2, 2), (out + 6, 5)]);
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    assert_eq!(wrapper(&mut e, "read", &[fd, out, 1]), 1);
    assert_eq!(raw(&mut e, READV, [alias, vectors, 2]), 5);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 6);
    assert_eq!(wrapper(&mut e, "readv", &[fd, vectors, 2]), 0);
    assert_eq!(e.read(out, 12).unwrap(), b"a\xccbc\xcc\xccdef\xcc\xcc\xcc");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn stderr_writev_keeps_partial_progress_only_after_the_whole_table_is_imported() {
    let mut e = Engine::new().unwrap();
    let page = wrapper(&mut e, "mmap", &[0, PAGE * 2, 3, 0x22, u64::MAX, 0]);
    assert_ne!(page, u64::MAX);
    let guard = page + PAGE;
    e.write(page, b"abc").unwrap();
    e.write_u64(guard - 16, page).unwrap();
    e.write_u64(guard - 8, 3).unwrap();
    assert_eq!(wrapper(&mut e, "mprotect", &[guard, PAGE, 0]), 0);
    // The first entry is readable but the second entry itself faults.
    check(&mut e, WRITEV, [2, guard - 16, 2], EFAULT);
    assert!(crate::stdio::captured_stderr(&e).is_empty());

    // Here the table is complete and only the second payload faults.
    let vectors = table(&mut e, &[(page, 3), (guard, 1), (page, 3)]);
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    assert_eq!(wrapper(&mut e, "writev", &[2, vectors, 3]), 3);
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(crate::stdio::captured_stderr(&e), b"abc");
    assert_eq!(raw(&mut e, WRITEV, [2, vectors, 3]), 3);
    assert_eq!(crate::stdio::captured_stderr(&e), b"abcabc");
}

#[test]
fn readv_imports_later_destinations_before_the_first_copy_overwrites_them() {
    let mut e = Engine::new().unwrap();
    let fd = e
        .descriptors
        .open_snapshot(0, b"abcdefghij".to_vec())
        .unwrap() as u64;
    let out = e.alloc_data(2, 8).unwrap();
    let ptr = table(&mut e, &[(0, 8), (out, 2)]);
    e.write_u64(ptr, ptr + 16).unwrap();
    assert_eq!(raw(&mut e, READV, [fd, ptr, (1 << 32) | 2]), 10);
    assert_eq!(e.read(ptr + 16, 8).unwrap(), b"abcdefgh");
    assert_eq!(e.read(out, 2).unwrap(), b"ij");
}

#[test]
fn large_snapshot_reads_budget_only_bytes_available_after_full_validation() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_snapshot(0, b"ab".to_vec()).unwrap() as u64;
    let out = e.alloc_data(3, 1).unwrap();
    e.write(out, b"---").unwrap();
    let large = super::MAX_TRANSFER + 1;
    let bad = table(&mut e, &[(out, 1), (LIMIT - 1, large)]);
    check(&mut e, READV, [fd, bad, 2], EFAULT);
    assert_eq!(e.descriptors.snapshot_position(fd as i32), Some(0));
    assert_eq!(raw(&mut e, 67, [fd, out, large, 1]), 1);
    assert_eq!(e.descriptors.snapshot_position(fd as i32), Some(0));
    let ptr = table(&mut e, &[(out, 2), (0, large)]);
    assert_eq!(raw(&mut e, READV, [fd, ptr, 2]), 2);
    assert_eq!(e.read(out, 3).unwrap(), b"ab-");
    check(&mut e, READV, [fd, ptr, 2], 0);
    assert_eq!(wrapper(&mut e, "read", &[fd, 0, large]), 0);
    assert_eq!(e.descriptors.snapshot_position(fd as i32), Some(2));
    assert_eq!(errno(&e), SENTINEL);
}
