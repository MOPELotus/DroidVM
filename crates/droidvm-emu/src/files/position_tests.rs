// AArch64 LP64 file-position ABI. Offsets and descriptor lifetimes follow
// Linux ksys_pread64, ksys_lseek, seq_lseek and the dup syscall.
use crate::{clocks, syscall::Abi, Engine, PAGE};

const SENTINEL: u32 = 71;
const EBADF: u32 = 9;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;
const ESPIPE: u32 = 29;
const SET: u64 = 0;
const CUR: u64 = 1;
const END: u64 = 2;

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_snapshot(0, b"abcdef".to_vec()).unwrap() as u64;
    let out = e.alloc_data(16, 8).unwrap();
    e.write(out, &[0xcc; 16]).unwrap();
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    (e, fd, out)
}

fn args(e: &mut Engine, values: &[u64]) {
    for (i, &value) in values.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
    }
}

fn errno(e: &Engine) -> u32 {
    let address = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(address, 4).unwrap().try_into().unwrap())
}

fn call(e: &mut Engine, name: &str, values: &[u64]) -> u64 {
    args(e, values);
    e.dispatch_host_import(name).unwrap();
    e.reg(0).unwrap()
}

fn raw(e: &mut Engine, nr: u64, values: &[u64]) -> i64 {
    let before = errno(e);
    args(e, values);
    super::syscall(e, nr, 0, Abi::Raw).unwrap();
    assert_eq!(errno(e), before);
    e.reg(0).unwrap() as i64
}

#[test]
fn duplicate_shares_position_but_reopening_a_reused_slot_is_independent() {
    let (mut e, fd, out) = fixture();
    let alias = call(&mut e, "dup", &[fd]);
    assert_eq!(alias, 4);
    let second = e.descriptors.open_snapshot(0, b"abcdef".to_vec()).unwrap() as u64;
    assert_eq!(call(&mut e, "read", &[fd, out, 2]), 2);
    assert_eq!(call(&mut e, "read", &[alias, out + 2, 1]), 1);
    assert_eq!(call(&mut e, "read", &[second, out + 3, 1]), 1);
    assert_eq!(e.read(out, 4).unwrap(), b"abca");
    assert_eq!(call(&mut e, "close", &[fd]), 0);
    let reused = e.descriptors.open_snapshot(0, b"xy".to_vec()).unwrap() as u64;
    assert_eq!(reused, fd);
    assert_eq!(call(&mut e, "read", &[alias, out, 3]), 3);
    assert_eq!(call(&mut e, "read", &[reused, out + 3, 2]), 2);
    assert_eq!(e.read(out, 5).unwrap(), b"defxy");
    assert_eq!(call(&mut e, "lseek", &[second, 0, CUR]), 1);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn seq_seek_keeps_wide_offsets_past_eof_and_supports_signed_relative_rewind() {
    let (mut e, fd, out) = fixture();
    let alias = call(&mut e, "syscall", &[23, fd]);
    let far = 0x1_0000_0001_u64;
    assert_eq!(call(&mut e, "lseek64", &[fd, far, SET]), far);
    assert_eq!(call(&mut e, "read", &[alias, out, 1]), 0);
    assert_eq!(call(&mut e, "syscall", &[62, alias, 0, CUR]), far);
    assert_eq!(
        call(&mut e, "lseek", &[alias, 4u64.wrapping_sub(far), CUR]),
        4
    );
    assert_eq!(call(&mut e, "read", &[fd, out, 4]), 2);
    assert_eq!(e.read(out, 3).unwrap(), [b'e', b'f', 0xcc]);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn seq_seek_rejects_end_and_negative_positions_without_advancing() {
    let (mut e, fd, out) = fixture();
    assert_eq!(raw(&mut e, 62, &[fd, 2, SET]), 2);
    for (offset, origin) in [(0, END), (u64::MAX, SET), ((-3i64) as u64, CUR)] {
        assert_eq!(raw(&mut e, 62, &[fd, offset, origin]), -22);
        assert_eq!(call(&mut e, "lseek", &[fd, offset, origin]), u64::MAX);
        assert_eq!(errno(&e), EINVAL);
        assert_eq!(call(&mut e, "lseek64", &[fd, 0, CUR]), 2);
    }
    assert_eq!(call(&mut e, "read", &[fd, out, 1]), 1);
    assert_eq!(e.read(out, 1).unwrap(), b"c");
}

#[test]
fn positioned_reads_do_not_advance_the_shared_description_even_at_eof() {
    let (mut e, fd, out) = fixture();
    let alias = raw(&mut e, 23, &[fd]) as u64;
    assert_eq!(call(&mut e, "lseek", &[fd, 3, SET]), 3);
    assert_eq!(call(&mut e, "pread", &[alias, out, 2, 1]), 2);
    assert_eq!(call(&mut e, "pread64", &[fd, out + 2, 4, 5]), 1);
    assert_eq!(call(&mut e, "syscall", &[67, alias, out + 3, 2, 0]), 2);
    assert_eq!(raw(&mut e, 67, &[fd, out + 5, 1, 1 << 32]), 0);
    assert_eq!(e.read(out, 5).unwrap(), b"bcfab");
    assert_eq!(call(&mut e, "read", &[alias, out, 1]), 1);
    assert_eq!(e.read(out, 1).unwrap(), b"d");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn partial_and_failed_pread_leave_the_cursor_and_unwritten_bytes_intact() {
    let (mut e, fd, out) = fixture();
    let page = call(&mut e, "mmap", &[0, 2 * PAGE, 3, 0x22, u64::MAX, 0]);
    assert_ne!(page, u64::MAX);
    let boundary = page + PAGE;
    e.write(boundary - 3, &[0xcc; 6]).unwrap();
    assert_eq!(call(&mut e, "mprotect", &[boundary, PAGE, 1]), 0);
    assert_eq!(call(&mut e, "lseek", &[fd, 1, SET]), 1);
    assert_eq!(call(&mut e, "pread64", &[fd, boundary - 2, 4, 2]), 2);
    assert_eq!(
        e.read(boundary - 3, 6).unwrap(),
        [0xcc, b'c', b'd', 0xcc, 0xcc, 0xcc]
    );
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(raw(&mut e, 67, &[fd, boundary, 1, 0]), -14);
    assert_eq!(call(&mut e, "pread", &[fd, boundary, 1, 0]), u64::MAX);
    assert_eq!(errno(&e), EFAULT);
    assert_eq!(call(&mut e, "read", &[fd, out, 2]), 2);
    assert_eq!(e.read(out, 2).unwrap(), b"bc");
}

#[test]
fn negative_pread_precedes_fd_lookup_and_streams_are_not_seekable() {
    let (mut e, _, out) = fixture();
    assert_eq!(raw(&mut e, 67, &[999, out, 1, u64::MAX]), -22);
    assert_eq!(raw(&mut e, 67, &[999, out, 1, 0]), -9);
    assert_eq!(raw(&mut e, 62, &[999, 0, SET]), -9);
    assert_eq!(raw(&mut e, 23, &[999]), -9);
    assert_eq!(call(&mut e, "pread64", &[999, out, 1, u64::MAX]), u64::MAX);
    assert_eq!(errno(&e), EINVAL);
    assert_eq!(call(&mut e, "dup", &[999]), u64::MAX);
    assert_eq!(errno(&e), EBADF);
    for stream in 0..3 {
        assert_eq!(raw(&mut e, 62, &[stream, 0, CUR]), -29);
        assert_eq!(call(&mut e, "lseek64", &[stream, 0, SET]), u64::MAX);
        assert_eq!(errno(&e), ESPIPE);
    }
    assert_eq!(raw(&mut e, 67, &[0, out, 1, 0]), -29);
}

#[test]
fn stdio_seek_tracks_the_open_description_after_reusing_stdin() {
    let (mut e, fd, out) = fixture();
    let stream = e.data_import("__sF").unwrap();
    assert_eq!(call(&mut e, "close", &[0]), 0);
    assert_eq!(call(&mut e, "dup", &[fd]), 0);
    assert_eq!(call(&mut e, "__sseek64", &[stream, 4, SET]), 4);
    assert_eq!(call(&mut e, "read", &[fd, out, 2]), 2);
    assert_eq!(e.read(out, 2).unwrap(), b"ef");
    assert_eq!(call(&mut e, "__sseek64", &[stream, 0, CUR]), 6);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn scalar_io_checks_the_full_user_range_before_eof_and_offset_overflow() {
    let (mut e, fd, _) = fixture();
    let limit = super::USER_LIMIT;
    assert_eq!(raw(&mut e, 67, &[fd, limit, 1, 6]), -14);
    assert_eq!(raw(&mut e, 67, &[fd, limit, 1, i64::MAX as u64]), -14);
    assert_eq!(raw(&mut e, 67, &[fd, limit, 1, u64::MAX]), -22);
    assert_eq!(raw(&mut e, 67, &[fd, limit - 1, 1, 6]), 0);
    assert_eq!(raw(&mut e, 67, &[fd, limit, 0, 6]), 0);
    assert_eq!(raw(&mut e, 62, &[fd, 6, SET]), 6);
    assert_eq!(raw(&mut e, 63, &[fd, limit - 1, 2]), -14);
    assert_eq!(raw(&mut e, 62, &[fd, 0, CUR]), 6);
    assert_eq!(raw(&mut e, 64, &[1, limit + 1, 0]), -14);
    assert_eq!(raw(&mut e, 64, &[fd, limit, 1]), -9);
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(call(&mut e, "pread64", &[fd, limit, 1, 6]), u64::MAX);
    assert_eq!(errno(&e), EFAULT);
}

#[test]
fn read_and_seek_reject_signed_offset_overflow_before_copying_any_data() {
    let (mut e, fd, out) = fixture();
    let end = i64::MAX as u64;
    assert_eq!(raw(&mut e, 62, &[fd, end, SET]), i64::MAX);
    for (nr, args) in [
        (62, &[fd, 1, CUR][..]),
        (67, &[fd, out, 1, end]),
        (63, &[fd, out, 1]),
    ] {
        assert_eq!(raw(&mut e, nr, args), -i64::from(EINVAL));
    }
    assert_eq!(raw(&mut e, 67, &[fd, out, 0, end]), 0);
    assert_eq!(raw(&mut e, 62, &[fd, 0, CUR]), i64::MAX);
    assert_eq!(raw(&mut e, 62, &[fd, end.wrapping_neg(), CUR]), 0);
    assert_eq!(e.read(out, 2).unwrap(), [0xcc; 2]);
}

#[test]
fn random_device_uses_noop_seek_and_positional_reads_keep_errno_intact() {
    let (mut e, _, out) = fixture();
    let fd = e.descriptors.open_urandom(0).unwrap() as u64;
    assert_eq!(call(&mut e, "lseek64", &[fd, 42, END]), 0);
    assert_eq!(raw(&mut e, 62, &[fd, u64::MAX, CUR]), 0);
    assert_eq!(raw(&mut e, 62, &[fd, 0, 5]), -i64::from(EINVAL));
    assert_eq!(call(&mut e, "pread", &[fd, out, 8, 12]), 8);
    assert_eq!(raw(&mut e, 62, &[fd, 0, CUR]), 0);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn dense_regular_file_seeks_share_a_cursor_and_pread_leaves_it_unchanged() {
    let mut e = Engine::new().unwrap();
    let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"abcdef"[..]);
    let fd = e.descriptors.open_regular(0, bytes.clone()).unwrap() as u64;
    let other = e.descriptors.open_regular(0, bytes).unwrap() as u64;
    let alias = call(&mut e, "dup", &[fd]);
    let out = e.alloc_data(8, 8).unwrap();
    assert_eq!(call(&mut e, "lseek64", &[alias, (-2_i64) as u64, END]), 4);
    assert_eq!(call(&mut e, "pread", &[fd, out, 2, 1]), 2);
    assert_eq!(raw(&mut e, 63, &[fd, out + 2, 6]), 2);
    assert_eq!(call(&mut e, "read", &[other, out + 4, 2]), 2);
    assert_eq!(e.read(out, 6).unwrap(), b"bcefab");
    assert_eq!(raw(&mut e, 62, &[alias, 0, CUR]), 6);
    assert_eq!(raw(&mut e, 62, &[fd, 3, 3]), 3);
    assert_eq!(raw(&mut e, 62, &[alias, 3, 4]), 6);
    assert_eq!(raw(&mut e, 62, &[alias, 2, END]), 8);
    assert_eq!(raw(&mut e, 63, &[fd, out, 1]), 0);
    assert_eq!(raw(&mut e, 64, &[alias, out, 1]), -9);
    assert_eq!(raw(&mut e, 62, &[fd, 0, CUR]), 8);
}

#[test]
fn regular_seek_failures_preserve_position_and_distinguish_enxio_from_einval() {
    for data in [&b""[..], &b"abc"[..]] {
        let mut e = Engine::new().unwrap();
        let fd = e.descriptors.open_regular(0, data.into()).unwrap() as u64;
        assert_eq!(raw(&mut e, 62, &[fd, 1, SET]), 1);
        for whence in [3, 4] {
            for offset in [data.len() as u64, u64::MAX, 99] {
                assert_eq!(raw(&mut e, 62, &[fd, offset, whence]), -6);
                assert_eq!(call(&mut e, "lseek", &[fd, offset, whence]), u64::MAX);
                assert_eq!(errno(&e), 6);
            }
        }
        assert_eq!(raw(&mut e, 62, &[fd, (-4_i64) as u64, END]), -22);
        assert_eq!(raw(&mut e, 62, &[fd, i64::MAX as u64, CUR]), -22);
        assert_eq!(raw(&mut e, 62, &[fd, 0, CUR]), 1);
    }
}

#[test]
fn writable_reads_follow_the_shared_cursor_and_validate_the_whole_vector() {
    let mut e = Engine::new().unwrap();
    let path = "/data/databases/file.db";
    e.mount_writable(b"/data/databases").unwrap();
    e.seed_writable_file(path, b"abcdef").unwrap();
    let fd = super::open_path(&mut e, path.as_bytes(), 2)
        .unwrap()
        .unwrap() as u64;
    let alias = call(&mut e, "dup", &[fd]);
    let buf = e.alloc_data(48, 8).unwrap();
    assert_eq!(call(&mut e, "read", &[fd, buf, 2]), 2);
    assert_eq!(raw(&mut e, 63, &[alias, buf + 2, 2]), 2);
    assert_eq!(call(&mut e, "pread64", &[alias, buf + 4, 2, 1]), 2);
    assert_eq!(e.read(buf, 6).unwrap(), b"abcdbc");
    assert_eq!(call(&mut e, "lseek", &[fd, 0, CUR]), 4);
    assert_eq!(call(&mut e, "lseek", &[alias, 9, SET]), 9);
    assert_eq!(call(&mut e, "read", &[fd, buf, 1]), 0);
    let end = i64::MAX as u64 - 1;
    assert_eq!(call(&mut e, "lseek", &[fd, end, SET]), end);
    for (i, item) in [buf, 1, buf + 1, 1].iter().enumerate() {
        e.write(buf + 8 + i as u64 * 8, &item.to_le_bytes())
            .unwrap();
    }
    assert_eq!(raw(&mut e, 65, &[alias, buf + 8, 2]), -i64::from(EINVAL));
    assert_eq!(raw(&mut e, 63, &[alias, buf, 2]), -i64::from(EINVAL));
    assert_eq!(call(&mut e, "lseek", &[fd, 0, CUR]), end);
}
