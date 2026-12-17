//! Descriptor commands through bionic and the guest `AArch64` SVC instruction.
use super::test_support::{errno, wrapper};
use crate::{clocks, Engine, Error};

const F_DUPFD: u64 = 0;
const F_GETFD: u64 = 1;
const F_SETFD: u64 = 2;
const F_GETFL: u64 = 3;
const F_SETFL: u64 = 4;
const O_NONBLOCK: u64 = 0x800;
const O_NOFOLLOW: u64 = 0x8000;
const O_LARGEFILE: u64 = 0x2_0000;
const F_DUPFD_CLOEXEC: u64 = 1030;
const EMFILE: u32 = 24;
const SENTINEL: u32 = 71;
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
    super::test_support::raw(e, 25, args)
}

#[test]
fn copies_select_the_lowest_eligible_hole_and_share_only_the_file_position() {
    let mut e = fixture();
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_DUPFD, HIGH | 6]), 6);
    assert_eq!(raw(&mut e, [3, F_DUPFD_CLOEXEC, 6]), 7);
    assert_eq!(raw(&mut e, [7, F_DUPFD, 0]), 5);
    assert!(e.descriptors.close(4));
    assert!(e.descriptors.close(6));
    assert_eq!(wrapper(&mut e, "fcntl", &[5, F_DUPFD_CLOEXEC, 5]), 6);
    assert!(e.descriptors.get(4).is_none());
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_GETFD]), 1);
    assert_eq!(raw(&mut e, [5, F_GETFD, u64::MAX]), 0);
    assert_eq!(raw(&mut e, [6, F_GETFD, 0]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[7, F_GETFD]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_SETFD, 0]), 0);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x800);
    assert_eq!(e.descriptors.get(6).unwrap().flags, 0x8_0800);
    assert_eq!(raw(&mut e, [7, F_GETFD, 0]), 1);
    let out = e.alloc_data(4, 1).unwrap();
    for (i, fd) in [3, 7, 6, 5].into_iter().enumerate() {
        assert_eq!(wrapper(&mut e, "read", &[fd, out + i as u64, 1]), 1);
    }
    assert_eq!(e.read(out, 4).unwrap(), b"abcd");
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn only_public_setfd_aborts_on_bits_other_than_fd_cloexec() {
    let mut e = fixture();
    assert_eq!(raw(&mut e, [HIGH | 3, HIGH | F_SETFD, 2]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_GETFD]), 0);
    for args in [[3, F_SETFD, 3], [3, F_SETFD, HIGH | 1], [8, F_SETFD, HIGH]] {
        for (index, value) in args.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
        }
        assert!(matches!(
            e.dispatch_host_import("fcntl"),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(errno(&e), SENTINEL);
    }
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x800);
    assert_eq!(wrapper(&mut e, "syscall", &[25, 3, F_SETFD, 3]), 0);
    assert_eq!(raw(&mut e, [3, F_GETFD, 0]), 1);
    assert_eq!(e.descriptors.get(3).unwrap().flags, 0x8_0800);
    assert_eq!(errno(&e), SENTINEL);
}

fn failure(e: &mut Engine, args: [u64; 3], code: u32) {
    clocks::set_errno(e, SENTINEL).unwrap();
    assert_eq!(raw(e, args) as i64, -i64::from(code));
    assert_eq!(wrapper(e, "fcntl", &args), u64::MAX);
    assert_eq!(errno(e), code);
}

#[test]
fn closed_guest_stdin_has_no_host_fallback_and_bad_source_precedes_bad_minimum() {
    let mut e = fixture();
    assert!(e.descriptors.close(0));
    for cmd in [F_GETFD, F_SETFD] {
        failure(&mut e, [0, cmd, 1], EBADF);
    }
    for cmd in [F_DUPFD, F_DUPFD_CLOEXEC] {
        failure(&mut e, [0, cmd, 8], EBADF);
        failure(&mut e, [3, cmd, 8], EINVAL);
        failure(&mut e, [3, cmd, u64::MAX], EINVAL);
    }
    assert!(e.descriptors.get(0).is_none());
    assert_eq!(raw(&mut e, [3, F_DUPFD, 0]), 0);
}

#[test]
fn capacity_is_measured_from_the_minimum_even_with_lower_slots_free() {
    let mut e = fixture();
    assert_eq!(raw(&mut e, [3, F_DUPFD, 7]), 7);
    failure(&mut e, [4, F_DUPFD_CLOEXEC, 7], EMFILE);
    assert_eq!(raw(&mut e, [4, F_DUPFD, 0]), 5);
    assert_eq!(raw(&mut e, [4, F_DUPFD_CLOEXEC, 0]), 6);
    for cmd in [F_DUPFD, F_DUPFD_CLOEXEC] {
        failure(&mut e, [3, cmd, 0], EMFILE);
        failure(&mut e, [3, cmd, 8], EINVAL);
        failure(&mut e, [8, cmd, 0], EBADF);
    }
    assert_eq!(raw(&mut e, [7, F_GETFD, 0]), 0);
    assert_eq!(raw(&mut e, [6, F_GETFD, 0]), 1);
}

#[test]
fn query_compares_open_file_identity_and_detects_closed_or_recycled_slots() {
    const QUERY: u64 = 1027;
    let mut e = fixture();
    let other = e
        .descriptors
        .open_snapshot(0x8_0800, b"abcd".to_vec())
        .unwrap() as u64;
    let alias = wrapper(&mut e, "dup", &[3]);
    assert_eq!(raw(&mut e, [3, QUERY, HIGH | alias]), 1);
    assert_eq!(raw(&mut e, [3, QUERY, other]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, QUERY, 3]), 1);
    assert_eq!(wrapper(&mut e, "close", &[3]), 0);
    failure(&mut e, [alias, QUERY, 3], EBADF);
    failure(&mut e, [3, QUERY, alias], EBADF);
    assert_eq!(wrapper(&mut e, "dup2", &[other, 3]), 3);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, QUERY, 3]), 0);
    assert_eq!(raw(&mut e, [3, QUERY, other]), 1);
}

#[test]
fn nonblocking_is_shared_across_aliases_without_changing_descriptor_flags() {
    let mut e = fixture();
    let alias = wrapper(&mut e, "dup", &[3]);
    let flags = wrapper(&mut e, "fcntl", &[3, F_GETFL]);
    assert_eq!(flags, O_LARGEFILE | O_NONBLOCK);
    assert_eq!(raw(&mut e, [alias, F_SETFL, flags & !O_NONBLOCK]), 0);
    assert_eq!(wrapper(&mut e, "syscall", &[25, 3, F_GETFL]), O_LARGEFILE);
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_SETFL, flags]), 0);
    assert_eq!(raw(&mut e, [alias, F_GETFL, 0]), flags);
    assert_eq!(wrapper(&mut e, "fcntl", &[3, F_GETFD]), 1);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_GETFD]), 0);
    assert_eq!(wrapper(&mut e, "fcntl", &[4, F_GETFL]), O_LARGEFILE);
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn status_round_trip_preserves_access_mode_and_open_flags_on_streams_and_files() {
    let mut e = fixture();
    let snapshot = e
        .descriptors
        .open_snapshot(O_NOFOLLOW as u32, vec![])
        .unwrap() as u64;
    let random = e.descriptors.open_urandom(0).unwrap() as u64;
    let null = e.descriptors.open_null(2).unwrap() as u64;
    for (fd, expected) in [
        (0, 0),
        (1, 1),
        (2, 1),
        (snapshot, O_LARGEFILE | O_NOFOLLOW),
        (random, O_LARGEFILE),
        (null, O_LARGEFILE | 2),
    ] {
        let flags = raw(&mut e, [fd, F_GETFL, 0]);
        assert_eq!(flags, expected);
        assert_eq!(
            wrapper(&mut e, "syscall", &[25, fd, F_SETFL, flags | O_NONBLOCK]),
            0
        );
        assert_eq!(
            wrapper(&mut e, "fcntl", &[fd, F_GETFL]),
            expected | O_NONBLOCK
        );
        assert_eq!(wrapper(&mut e, "fcntl", &[fd, F_SETFL, flags]), 0);
        assert_eq!(raw(&mut e, [fd, F_GETFL, 0]), expected);
    }
    assert_eq!(errno(&e), SENTINEL);
}

#[test]
fn status_commands_reject_closed_sources_through_all_three_entry_points() {
    let mut e = fixture();
    assert!(e.descriptors.close(4));
    for (command, argument) in [(F_GETFL, 0), (F_SETFL, O_NONBLOCK)] {
        failure(&mut e, [4, command, argument], EBADF);
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        assert_eq!(
            wrapper(&mut e, "syscall", &[25, 4, command, argument]),
            u64::MAX
        );
        assert_eq!(errno(&e), EBADF);
    }
}

#[test]
fn failed_direct_io_request_does_not_change_nonblocking_state() {
    let mut e = fixture();
    let original = wrapper(&mut e, "fcntl", &[3, F_GETFL]);
    failure(&mut e, [3, F_SETFL, 0x1_0000], EINVAL);
    assert_eq!(raw(&mut e, [3, F_GETFL, 0]), original);
    let null = e.descriptors.open_null(2).unwrap() as u64;
    assert_eq!(raw(&mut e, [null, F_SETFL, 0x2000 | O_NONBLOCK]), 0);
    assert_eq!(
        raw(&mut e, [null, F_GETFL, 0]),
        O_LARGEFILE | O_NONBLOCK | 2
    );
}

#[test]
fn append_and_nonblocking_are_replaced_together_on_the_shared_file() {
    let mut e = fixture();
    let alias = wrapper(&mut e, "dup", &[3]);
    let append = 0x400;
    assert_eq!(raw(&mut e, [3, F_SETFL, HIGH | append]), 0);
    assert_eq!(
        wrapper(&mut e, "fcntl", &[alias, F_GETFL]),
        O_LARGEFILE | append
    );
    failure(&mut e, [alias, F_SETFL, 0x1_0000 | O_NONBLOCK], EINVAL);
    assert_eq!(raw(&mut e, [3, F_GETFL, 0]), O_LARGEFILE | append);
    assert_eq!(wrapper(&mut e, "fcntl", &[alias, F_SETFL, O_NONBLOCK]), 0);
    assert_eq!(raw(&mut e, [3, F_GETFL, 0]), O_LARGEFILE | O_NONBLOCK);
    assert_eq!(raw(&mut e, [3, F_GETFD, 0]), 1);
}
