//! Android 16 common `mm/madvise.c`: `do_madvise` checks the behavior and
//! alignment before its zero-length fast path. `madvise_walk_vmas` visits
//! mapped areas on both sides of a hole before reporting ENOMEM.
use crate::{clocks, heap, syscall, Engine, Error, Module, RegisterARM64, PAGE, STACK_TOP};
use unicorn_engine::{uc_error, unicorn_const::Prot};

const DONTNEED: u32 = 4;
const DONTNEED_LOCKED: u32 = 24;
const GUARD_INSTALL: u32 = 102;
const ENOMEM: u32 = 12;
const EINVAL: u32 = 22;
const SENTINEL: u32 = 77;

fn invoke(
    engine: &mut Engine,
    name: &str,
    start: u64,
    len: u64,
    advice: u32,
) -> Result<u64, Error> {
    // Only the low word of int behavior is significant. Both the address
    // and size_t arguments are full width. Neither libc path takes x8.
    let behavior = 0xabcd_1234_0000_0000 | u64::from(advice);
    let [x0, x1, x2, x3] = match name {
        "madvise" => [start, len, behavior, u64::MAX],
        "syscall" => [233, start, len, behavior],
        _ => unreachable!(),
    };
    for (reg, value) in [
        (RegisterARM64::X0, x0),
        (RegisterARM64::X1, x1),
        (RegisterARM64::X2, x2),
        (RegisterARM64::X3, x3),
        (RegisterARM64::X8, 178),
    ] {
        engine.uc.reg_write(reg, value)?;
    }
    syscall::call(engine, name)?;
    engine.reg(0)
}

fn errno(engine: &Engine) -> u32 {
    let address = clocks::errno_cell(engine).unwrap();
    u32::from_le_bytes(engine.read(address, 4).unwrap().try_into().unwrap())
}

fn assert_filled(engine: &Engine, start: u64, len: u64, byte: u8) {
    assert_eq!(
        engine.read(start, len as usize).unwrap(),
        vec![byte; len as usize]
    );
}

#[test]
fn libc_and_syscall_discard_only_the_rounded_anonymous_range() {
    let mut engine = Engine::new().unwrap();
    let heap_base = heap::allocate(&mut engine, 4 * PAGE).unwrap().unwrap();
    let stack_base = STACK_TOP - 4 * PAGE;
    for (name, base, advice) in [
        ("madvise", heap_base, DONTNEED),
        ("syscall", stack_base, DONTNEED_LOCKED),
        ("madvise", stack_base, DONTNEED),
        ("syscall", heap_base, DONTNEED_LOCKED),
    ] {
        engine
            .write(base, &vec![0xa5; (4 * PAGE) as usize])
            .unwrap();
        clocks::set_errno(&mut engine, SENTINEL).unwrap();
        assert_eq!(
            invoke(&mut engine, name, base + PAGE, PAGE + 1, advice).unwrap(),
            0
        );
        assert_eq!(errno(&engine), SENTINEL);
        assert_filled(&engine, base, PAGE, 0xa5);
        assert_filled(&engine, base + PAGE, 2 * PAGE, 0);
        assert_filled(&engine, base + 3 * PAGE, PAGE, 0xa5);
    }
    heap::release(&mut engine, heap_base).unwrap();
}

#[test]
fn validation_precedes_zero_length_and_detects_both_kinds_of_overflow() {
    let mut engine = Engine::new().unwrap();
    let base = STACK_TOP - PAGE;
    engine.write(base, b"keep").unwrap();
    for name in ["madvise", "syscall"] {
        for (address, len, advice) in [
            (base, PAGE, 5),
            (base, PAGE, 0x7fff_ffff),
            (0, 0, u32::MAX),
            (base + 1, 0, DONTNEED),
            (base + 1, PAGE, DONTNEED),
            (0, u64::MAX, DONTNEED),
            (base, !(PAGE - 1), DONTNEED),
        ] {
            clocks::set_errno(&mut engine, SENTINEL).unwrap();
            assert_eq!(
                invoke(&mut engine, name, address, len, advice).unwrap(),
                u64::MAX
            );
            assert_eq!(errno(&engine), EINVAL);
            assert_eq!(engine.read(base, 4).unwrap(), b"keep");
        }
        // No VMA is needed for an empty range, even for a recognized
        // behavior whose nonempty operation the VM cannot perform.
        for advice in [DONTNEED, DONTNEED_LOCKED, GUARD_INSTALL] {
            clocks::set_errno(&mut engine, SENTINEL).unwrap();
            assert_eq!(invoke(&mut engine, name, 0, 0, advice).unwrap(), 0);
            assert_eq!(errno(&engine), SENTINEL);
        }
    }
}

#[test]
fn full_width_unmapped_address_does_not_alias_the_low_stack_page() {
    let mut engine = Engine::new().unwrap();
    let low = STACK_TOP - PAGE;
    let high = (1_u64 << 44) | low;
    engine.write(low, b"keep").unwrap();
    for name in ["madvise", "syscall"] {
        clocks::set_errno(&mut engine, SENTINEL).unwrap();
        assert_eq!(
            invoke(&mut engine, name, high, PAGE, DONTNEED).unwrap(),
            u64::MAX
        );
        assert_eq!(errno(&engine), ENOMEM);
        assert_eq!(engine.read(low, 4).unwrap(), b"keep");
    }
}

#[test]
fn releasing_a_heap_block_keeps_its_anonymous_pages_mapped() {
    let mut engine = Engine::new().unwrap();
    let base = heap::allocate(&mut engine, PAGE).unwrap().unwrap();
    engine.write(base, b"discard").unwrap();
    heap::release(&mut engine, base).unwrap();
    clocks::set_errno(&mut engine, SENTINEL).unwrap();
    assert_eq!(
        invoke(&mut engine, "madvise", base, PAGE, DONTNEED).unwrap(),
        0
    );
    assert_eq!(errno(&engine), SENTINEL);
    let reused = heap::allocate(&mut engine, PAGE).unwrap().unwrap();
    assert_eq!(reused, base);
    assert_filled(&engine, reused, PAGE, 0);
}

#[test]
fn a_hole_reports_enomem_after_discarding_mapped_pages_on_both_sides() {
    let mut engine = Engine::new().unwrap();
    let base = heap::allocate(&mut engine, 4 * PAGE).unwrap().unwrap();
    engine
        .write(base, &vec![0x6d; (4 * PAGE) as usize])
        .unwrap();
    engine.uc.mem_unmap(base + PAGE, PAGE).unwrap();
    clocks::set_errno(&mut engine, SENTINEL).unwrap();
    assert_eq!(
        invoke(&mut engine, "syscall", base, 2 * PAGE + 1, DONTNEED).unwrap(),
        u64::MAX
    );
    assert_eq!(errno(&engine), ENOMEM);
    assert_filled(&engine, base, PAGE, 0);
    assert!(matches!(
        engine.read(base + PAGE, 1),
        Err(Error::Unicorn(uc_error::READ_UNMAPPED))
    ));
    assert_filled(&engine, base + 2 * PAGE, PAGE, 0);
    assert_filled(&engine, base + 3 * PAGE, PAGE, 0x6d);
}

#[test]
fn a_trailing_hole_is_not_silently_truncated_at_the_end_of_the_stack() {
    let mut engine = Engine::new().unwrap();
    let last = STACK_TOP - PAGE;
    engine.write(last, b"discard").unwrap();
    clocks::set_errno(&mut engine, SENTINEL).unwrap();
    assert_eq!(
        invoke(&mut engine, "madvise", last, PAGE + 1, DONTNEED_LOCKED).unwrap(),
        u64::MAX
    );
    assert_eq!(errno(&engine), ENOMEM);
    assert_filled(&engine, last, PAGE, 0);
}

#[test]
fn a_prot_none_page_is_mapped_and_retains_its_permissions_after_discard() {
    let mut engine = Engine::new().unwrap();
    let base = STACK_TOP - 2 * PAGE;
    engine.write(base, &vec![0xce; PAGE as usize]).unwrap();
    engine.uc.mem_protect(base, PAGE, Prot::NONE).unwrap();
    clocks::set_errno(&mut engine, SENTINEL).unwrap();
    assert_eq!(
        invoke(&mut engine, "madvise", base, 1, DONTNEED).unwrap(),
        0
    );
    assert_eq!(errno(&engine), SENTINEL);
    assert!(matches!(
        engine.read(base, 1),
        Err(Error::Unicorn(uc_error::READ_PROT))
    ));
    assert!(matches!(
        engine.write(base, &[1]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    engine.uc.mem_protect(base, PAGE, Prot::READ).unwrap();
    assert_filled(&engine, base, PAGE, 0);
}

#[test]
fn module_pages_and_unmodeled_behavior_cannot_claim_a_successful_discard() {
    let mut engine = Engine::new().unwrap();
    let size = PAGE + 17;
    let base = engine.reserve_module(size).unwrap();
    engine
        .push_module(Module {
            name: "fixture.so".into(),
            base,
            size,
        })
        .unwrap();
    let stack = STACK_TOP - PAGE;
    for (address, advice) in [
        (base, DONTNEED),
        (base + PAGE, DONTNEED_LOCKED),
        (stack, GUARD_INSTALL),
    ] {
        engine.write(address, &vec![0x37; PAGE as usize]).unwrap();
        clocks::set_errno(&mut engine, SENTINEL).unwrap();
        assert!(matches!(
            invoke(&mut engine, "madvise", address, PAGE, advice),
            Err(Error::UnsupportedImport(_))
        ));
        assert_eq!(errno(&engine), SENTINEL);
        assert_filled(&engine, address, PAGE, 0x37);
    }
}
