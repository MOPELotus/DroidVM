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
