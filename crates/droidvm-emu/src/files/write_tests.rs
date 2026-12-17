use super::{
    open_path,
    test_support::{errno, raw, wrapper},
};
use crate::{clocks, Engine};
const PATH: &str = "/data/files/state";
const SENTINEL: u32 = 71;

fn fixture(flags: u32) -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    e.mount_writable(b"/data/files").unwrap();
    let fd = open_path(&mut e, PATH.as_bytes(), flags | 0x40)
        .unwrap()
        .unwrap() as u64;
    let input = e.alloc_data(8, 8).unwrap();
    e.write(input, b"abcdef").unwrap();
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    (e, fd, input)
}

#[test]
fn append_updates_shared_position_to_actual_end_even_after_seek() {
    let (mut e, fd, input) = fixture(0x401);
    let alias = wrapper(&mut e, "dup", &[fd]);
    assert_eq!(wrapper(&mut e, "write", &[fd, input, 3]), 3);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 1, 0]), 1);
    assert_eq!(wrapper(&mut e, "write", &[fd, input, 0]), 0);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 0, 1]), 1);
    assert_eq!(wrapper(&mut e, "write", &[fd, input + 3, 3]), 3);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 0, 1]), 6);
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"abcdef");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn write_stops_at_the_file_limit_and_distinguishes_overflow_from_bad_memory() {
    let (mut e, fd, input) = fixture(2);
    let limit = droidvm_fs::MAX_WRITABLE_FILE as u64;
    assert_eq!(wrapper(&mut e, "lseek", &[fd, limit - 1, 0]), limit - 1);
    assert_eq!(raw(&mut e, 64, [fd, input, 2]), 1);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), limit);
    assert_eq!(raw(&mut e, 64, [fd, input, 1]) as i64, -27);
    assert_eq!(
        wrapper(&mut e, "lseek", &[fd, i64::MAX as u64, 0]),
        i64::MAX as u64
    );
    assert_eq!(raw(&mut e, 64, [fd, input, 1]) as i64, -22);
    assert_eq!(raw(&mut e, 64, [fd, super::USER_LIMIT, 1]) as i64, -14);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn pwrite_aliases_libc_syscall_and_svc_share_bytes_without_moving_dup_cursor() {
    let (mut e, fd, input) = fixture(2);
    let alias = wrapper(&mut e, "dup", &[fd]);
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 4, 0]), 4);
    assert_eq!(wrapper(&mut e, "pwrite", &[fd, input, 2, 0]), 2);
    assert_eq!(wrapper(&mut e, "pwrite64", &[alias, input + 2, 2, 2]), 2);
    assert_eq!(wrapper(&mut e, "syscall", &[68, fd, input + 4, 2, 5]), 2);
    assert_eq!(raw(&mut e, 68, [alias, input + 1, 2, 2]), 2);
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"abbc\0ef");
    assert_eq!(wrapper(&mut e, "lseek", &[alias, 0, 1]), 4);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 4);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn linux_pwrite_honors_append_after_validating_original_offset() {
    let (mut e, fd, input) = fixture(0x401);
    assert_eq!(raw(&mut e, 68, [fd, input, 3, 1 << 32]), 3);
    assert_eq!(raw(&mut e, 68, [fd, input, 1, i64::MAX as u64]) as i64, -22);
    assert_eq!(wrapper(&mut e, "pwrite", &[fd, input + 3, 3, 0]), 3);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 0);
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"abcdef");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn positioned_write_errors_follow_linux_check_order_and_preserve_raw_errno() {
    let (mut e, fd, input) = fixture(2);
    let readonly = open_path(&mut e, PATH.as_bytes(), 0).unwrap().unwrap() as u64;
    let bad = super::USER_LIMIT;
    for (target, buffer, count, pos, expected) in [
        (999, bad, 1, u64::MAX, -22),
        (999, bad, 1, 0, -9),
        (0, bad, 1, 0, -29),
        (2, input, 0, 0, -29),
        (readonly, bad, 1, 0, -9),
        (fd, bad, 1, i64::MAX as u64, -14),
        (fd, bad, 0, i64::MAX as u64, 0),
        (fd, input, 1, i64::MAX as u64, -22),
        (fd, input, 1, 1 << 32, -27),
        (fd, 0, 1, 0, -14),
    ] {
        assert_eq!(
            raw(&mut e, 68, [target, buffer, count, pos]) as i64,
            expected
        );
    }
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(
        wrapper(&mut e, "pwrite64", &[fd, input, 1, 1 << 32]),
        u64::MAX
    );
    assert_eq!(errno(&e), 27);
    assert_eq!(
        wrapper(&mut e, "syscall", &[68, fd, input, 1, u64::MAX]),
        u64::MAX
    );
    assert_eq!(errno(&e), 22);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 0);
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"");
}

#[test]
fn partial_pwrite_keeps_only_committed_prefix_and_leaves_cursor_untouched() {
    let (mut e, fd, _) = fixture(2);
    let page = wrapper(&mut e, "mmap", &[0, 2 * crate::PAGE, 3, 0x22, u64::MAX, 0]);
    assert_ne!(page, u64::MAX);
    let boundary = page + crate::PAGE;
    e.write(boundary - 2, b"abcd").unwrap();
    assert_eq!(wrapper(&mut e, "mprotect", &[boundary, crate::PAGE, 0]), 0);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 9, 0]), 9);
    assert_eq!(raw(&mut e, 68, [fd, boundary - 2, 4, 1]), 2);
    assert_eq!(raw(&mut e, 68, [fd, boundary, 2, 0]) as i64, -14);
    assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 9);
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"\0ab");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn null_pwrite_validates_user_range_and_clamps_without_reading_the_source() {
    let mut e = Engine::new().unwrap();
    let fd = open_path(&mut e, b"/dev/null", 1).unwrap().unwrap() as u64;
    let cap = super::MAX_RW_COUNT;
    assert_eq!(raw(&mut e, 68, [fd, 0, cap + 1, 1 << 32]), cap);
    assert_eq!(raw(&mut e, 68, [fd, super::USER_LIMIT, 1, 0]) as i64, -14);
    assert_eq!(raw(&mut e, 68, [fd, 0, 1, i64::MAX as u64]) as i64, -22);
}
