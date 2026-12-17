//! `AArch64` `dup2` is a libc wrapper. Only `dup3` has a native syscall (24).
use super::test_support::{errno, wrapper};
use crate::{clocks, Engine};

const SENTINEL: u32 = 71;
const CLOEXEC: u64 = 0x8_0000;
const HIGH: u64 = 0xdead_beef_0000_0000;
const EBADF: u32 = 9;
const EINVAL: u32 = 22;

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.descriptors = droidvm_fs::Descriptors::new(8);
    assert_eq!(
        e.descriptors
            .open_snapshot(0x8_0800, b"abcd".to_vec())
            .unwrap(),
        3
    );
    assert_eq!(e.descriptors.open_snapshot(0, b"xy".to_vec()).unwrap(), 4);
    clocks::set_errno(&mut e, SENTINEL).unwrap();
    e
}

fn raw(e: &mut Engine, args: [u64; 3]) -> u64 {
    super::test_support::raw(e, 24, args)
}

#[test]
fn dup2_replaces_only_the_target_and_shares_the_sources_cursor() {
    let mut e = fixture();
    let out = e.alloc_data(8, 8).unwrap();
    let old_alias = wrapper(&mut e, "dup", &[4]);
    assert_eq!(old_alias, 5);
    assert_eq!(wrapper(&mut e, "read", &[4, out, 1]), 1);
    assert_eq!(wrapper(&mut e, "read", &[3, out + 1, 1]), 1);
    assert_eq!(wrapper(&mut e, "dup2", &[HIGH | 3, HIGH | 4]), 4);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x8_0800);
    assert_eq!(e.descriptors.get(4).unwrap().flags, 0x800);
    for (i, fd) in [4, 3, old_alias].into_iter().enumerate() {
        assert_eq!(wrapper(&mut e, "read", &[fd, out + 2 + i as u64, 1]), 1);
    }
    assert_eq!(e.read(out, 5).unwrap(), b"xabcy");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn same_number_dup2_checks_validity_and_preserves_cloexec_while_dup3_rejects_it() {
    let mut e = fixture();
    assert_eq!(wrapper(&mut e, "dup2", &[HIGH | 3, 3]), 3);
    assert_eq!(errno(&e), SENTINEL);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x8_0800);
    assert_eq!(wrapper(&mut e, "dup2", &[6, 6]), u64::MAX);
    assert_eq!(errno(&e), EBADF);
    for fd in [3, 6] {
        assert_eq!(raw(&mut e, [fd, fd, 0]) as i64, -22);
        assert_eq!(wrapper(&mut e, "dup3", &[fd, fd, 0]), u64::MAX);
        assert_eq!(errno(&e), EINVAL);
    }
}

#[test]
fn dup3_truncates_all_three_arguments_and_sets_descriptor_flags_independently() {
    let mut e = fixture();
    assert_eq!(raw(&mut e, [HIGH | 3, HIGH | 7, HIGH]), 7);
    assert_eq!(e.descriptors.get(7).unwrap().flags, 0x800);
    assert_eq!(
        wrapper(&mut e, "dup3", &[HIGH | 7, HIGH | 4, HIGH | CLOEXEC]),
        4
    );
    assert_eq!(e.descriptors.get(4).unwrap().flags, 0x8_0800);
    assert_eq!(e.descriptors.get(7).unwrap().flags, 0x800);
    assert_eq!(wrapper(&mut e, "lseek", &[4, 2, 0]), 2);
    assert_eq!(wrapper(&mut e, "lseek", &[3, 0, 1]), 2);
    assert_eq!(wrapper(&mut e, "syscall", &[24, 3, 4, 0]), 4);
    assert_eq!(e.descriptors.get(4).unwrap().flags, 0x800);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn failed_replacement_preserves_the_target_and_only_libc_sets_errno() {
    let mut e = fixture();
    for (args, code) in [
        ([6, 4, 0], EBADF),
        ([3, 8, 0], EBADF),
        ([3, u64::MAX, 0], EBADF),
        ([3, 4, 0x800], EINVAL),
        ([6, 8, 0x800], EINVAL),
    ] {
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        assert_eq!(raw(&mut e, args) as i64, -i64::from(code));
        assert_eq!(wrapper(&mut e, "dup3", &args), u64::MAX);
        assert_eq!(errno(&e), code);
        if code == EBADF {
            clocks::set_errno(&mut e, SENTINEL).unwrap();
            assert_eq!(wrapper(&mut e, "dup2", &args[..2]), u64::MAX);
            assert_eq!(errno(&e), EBADF);
        }
    }
    let out = e.alloc_data(2, 1).unwrap();
    assert_eq!(wrapper(&mut e, "read", &[4, out, 2]), 2);
    assert_eq!(e.read(out, 2).unwrap(), b"xy");
}
