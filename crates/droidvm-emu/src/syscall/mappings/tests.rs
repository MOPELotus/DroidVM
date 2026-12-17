// Android AArch64 uses 64-bit addresses, lengths and byte offsets. Exercise
// both the named libc entry points and the shifted syscall(2) arguments.
use crate::{clocks, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::uc_error;

const PRIVATE_ANON: u64 = 0x02 | 0x20;
const READ: u64 = 1;
const RW: u64 = READ | 2;
const ENOMEM: u32 = 12;
const EINVAL: u32 = 22;
const SENTINEL: u32 = 71;

pub(super) fn call(e: &mut Engine, name: &str, args: &[u64], expected_errno: u32) -> u64 {
    clocks::set_errno(e, SENTINEL).unwrap();
    let regs = [
        RegisterARM64::X0,
        RegisterARM64::X1,
        RegisterARM64::X2,
        RegisterARM64::X3,
        RegisterARM64::X4,
        RegisterARM64::X5,
        RegisterARM64::X6,
    ];
    for (index, reg) in regs.into_iter().enumerate() {
        e.uc.reg_write(reg, args.get(index).copied().unwrap_or(u64::MAX))
            .unwrap();
    }
    // A libc call must not use the raw SVC syscall number in X8.
    e.uc.reg_write(RegisterARM64::X8, 172).unwrap();
    e.dispatch_host_import(name).unwrap();
    let slot = clocks::errno_cell(e).unwrap();
    assert_eq!(e.read(slot, 4).unwrap(), expected_errno.to_le_bytes());
    e.reg(0).unwrap()
}

fn map(e: &mut Engine, name: &str, hint: u64, len: u64, prot: u64) -> u64 {
    let args = [222, hint, len, prot, PRIVATE_ANON, u64::MAX, 0];
    let offset = usize::from(name != "syscall");
    let base = call(e, name, &args[offset..], SENTINEL);
    assert_ne!(base, u64::MAX);
    assert_eq!(base % PAGE, 0);
    base
}

#[test]
fn named_and_wrapped_mappings_are_zeroed_and_round_the_length_up() {
    let mut e = Engine::new().unwrap();
    for name in ["mmap", "mmap64", "syscall"] {
        let base = map(&mut e, name, 0, PAGE + 1, RW);
        assert!(e
            .read(base, (2 * PAGE) as usize)
            .unwrap()
            .iter()
            .all(|&b| b == 0));
        e.write(base + 2 * PAGE - 1, &[0xab]).unwrap();
        assert_eq!(call(&mut e, "syscall", &[215, base, PAGE + 1], SENTINEL), 0);
        for address in [base, base + 2 * PAGE - 1] {
            assert!(matches!(
                e.read(address, 1),
                Err(Error::Unicorn(uc_error::READ_UNMAPPED))
            ));
        }
    }
}

#[test]
fn occupied_hint_does_not_replace_live_pages_and_freed_holes_can_be_reused() {
    let mut e = Engine::new().unwrap();
    let base = map(&mut e, "mmap", 0, 3 * PAGE, RW);
    let middle = base + PAGE;
    let last = middle + PAGE;
    for (addr, byte) in [(base, 1), (middle, 2), (last, 3)] {
        e.write(addr, &[byte]).unwrap();
    }

    let other = map(&mut e, "mmap64", middle, PAGE, RW);
    assert!(other < base || other >= last + PAGE);
    e.write(other, &[4]).unwrap();
    assert_eq!(e.read(middle, 1).unwrap(), [2]);

    for _ in 0..2 {
        assert_eq!(call(&mut e, "munmap", &[middle, 1], SENTINEL), 0);
        assert!(matches!(
            e.write(middle, &[5]),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
    }
    assert_eq!(
        call(&mut e, "mprotect", &[middle, PAGE, READ], ENOMEM),
        u64::MAX
    );
    let replacement = map(&mut e, "syscall", middle, PAGE, RW);
    assert_eq!(replacement, middle);
    assert_eq!(e.read(replacement, 1).unwrap(), [0]);
    assert_eq!(e.read(base, 1).unwrap(), [1]);
    assert_eq!(e.read(last, 1).unwrap(), [3]);
    assert_eq!(e.read(other, 1).unwrap(), [4]);
}

#[test]
fn changing_a_subrange_preserves_its_bytes_and_neighboring_page_permissions() {
    let mut e = Engine::new().unwrap();
    let base = map(&mut e, "mmap", 0, 3 * PAGE, RW);
    let middle = base + PAGE;
    e.write(middle - 1, &[1, 2]).unwrap();
    assert_eq!(
        call(&mut e, "syscall", &[226, middle, 1, READ], SENTINEL),
        0
    );
    assert!(matches!(
        e.write(middle - 1, &[3, 4]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(e.read(middle - 1, 2).unwrap(), [1, 2]);
    assert!(matches!(
        e.write(middle + PAGE - 1, &[5]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    e.write(middle - 1, &[6]).unwrap();
    e.write(middle + PAGE, &[7]).unwrap();

    assert_eq!(call(&mut e, "mprotect", &[middle, PAGE, 0], SENTINEL), 0);
    assert!(matches!(
        e.read(middle, 1),
        Err(Error::Unicorn(uc_error::READ_PROT))
    ));
    assert!(matches!(
        e.write(middle, &[8]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(call(&mut e, "mprotect", &[middle, PAGE, RW], SENTINEL), 0);
    assert_eq!(e.read(middle - 1, 2).unwrap(), [6, 2]);
    assert_eq!(e.read(middle + PAGE, 1).unwrap(), [7]);
    e.write(middle, &[8]).unwrap();
}

#[test]
fn invalid_lengths_offsets_and_unaligned_addresses_report_einval_without_mutation() {
    let mut e = Engine::new().unwrap();
    let base = map(&mut e, "mmap", 0, PAGE, RW);
    e.write(base, b"keep").unwrap();
    for (len, offset) in [(0, 0), (PAGE, 1)] {
        let args = [222, 0, len, RW, PRIVATE_ANON, u64::MAX, offset];
        assert_eq!(call(&mut e, "syscall", &args, EINVAL), u64::MAX);
        assert_eq!(call(&mut e, "mmap64", &args[1..], EINVAL), u64::MAX);
    }
    assert_eq!(call(&mut e, "munmap", &[base, 0], EINVAL), u64::MAX);
    assert_eq!(call(&mut e, "munmap", &[base + 1, PAGE], EINVAL), u64::MAX);
    assert_eq!(
        call(&mut e, "mprotect", &[base + 1, PAGE, READ], EINVAL),
        u64::MAX
    );
    assert_eq!(e.read(base, 4).unwrap(), b"keep");
    e.write(base, b"done").unwrap();
}

#[test]
fn fixed_noreplace_preserves_occupants_and_anonymous_discard_preserves_protection() {
    let mut e = Engine::new().unwrap();
    let p = map(&mut e, "mmap", 0, PAGE, RW);
    e.write(p, b"data").unwrap();
    let args = [p, PAGE, RW, PRIVATE_ANON | 0x10_0000, u64::MAX, 0];
    assert_eq!(call(&mut e, "mmap", &args, 17), u64::MAX);
    assert_eq!(e.read(p, 4).unwrap(), b"data");
    assert_eq!(call(&mut e, "mprotect", &[p, PAGE, READ], SENTINEL), 0);
    assert_eq!(call(&mut e, "madvise", &[p, PAGE, 4], SENTINEL), 0);
    assert_eq!(e.read(p, 4).unwrap(), [0; 4]);
    assert!(matches!(
        e.write(p, &[0]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(call(&mut e, "munmap", &[p, PAGE], SENTINEL), 0);
    assert_eq!(call(&mut e, "mmap", &args, SENTINEL), p);
}

#[test]
fn protection_stops_at_the_first_hole_and_unmap_skips_that_hole() {
    let mut e = Engine::new().unwrap();
    let p = map(&mut e, "mmap", 0, 3 * PAGE, RW);
    assert_eq!(call(&mut e, "munmap", &[p + PAGE, PAGE], SENTINEL), 0);
    assert_eq!(
        call(&mut e, "mprotect", &[p, 3 * PAGE, READ], ENOMEM),
        u64::MAX
    );
    assert!(matches!(
        e.write(p, &[0]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    e.write(p + 2 * PAGE, &[1]).unwrap();
    assert_eq!(call(&mut e, "munmap", &[p, 3 * PAGE], SENTINEL), 0);
    for addr in [p, p + PAGE, p + 2 * PAGE] {
        assert!(matches!(
            e.read(addr, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
}

fn library(e: &mut Engine) -> u64 {
    let mut image = vec![0; 120];
    image[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (offset, value) in [(16, 3u16), (18, 183), (52, 64), (54, 56), (56, 1)] {
        image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [(20, 1u32), (64, 1), (68, 4)] {
        image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [(32, 64u64), (96, 120), (104, PAGE + 16), (112, PAGE)] {
        image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    e.load_library("data.so", &image).unwrap().base
}

#[test]
fn mprotect_changes_only_the_selected_file_pages_and_stops_at_the_guard() {
    let mut e = Engine::new().unwrap();
    let start = library(&mut e);
    let next = library(&mut e);
    assert!(e.write(start, b"x").is_err());
    assert_eq!(call(&mut e, "mprotect", &[start, 1, RW], SENTINEL), 0);
    e.write(start, b"x").unwrap();
    assert!(e.write(start + PAGE, b"y").is_err());
    assert_eq!(
        call(
            &mut e,
            "mprotect",
            &[start + PAGE, next - start, RW],
            ENOMEM
        ),
        u64::MAX
    );
    e.write(start + 2 * PAGE - 1, b"y").unwrap();
    assert!(e.read(start + 2 * PAGE, 1).is_err());
    assert!(e.write(next, b"z").is_err());
    assert_eq!(
        call(&mut e, "mprotect", &[start, 2 * PAGE, READ], SENTINEL),
        0
    );
    assert!(e.write(start, b"z").is_err());
    assert_eq!(e.read(start, 1).unwrap(), b"x");
}
