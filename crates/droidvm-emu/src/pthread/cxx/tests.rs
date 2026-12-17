// Android 16 bionic __cxa_thread_atexit_impl.cpp. Keep guest offsets independent
// of the implementation to exercise the LP64 thread record and destructor ABI.
use super::{complete, pop};
use crate::{elf, tls, Engine, Error, RegisterARM64};

fn invoke(e: &mut Engine, name: &str, args: [u64; 3]) -> Result<u64, Error> {
    for (reg, value) in [RegisterARM64::X0, RegisterARM64::X1, RegisterARM64::X2]
        .into_iter()
        .zip(args)
    {
        e.uc.reg_write(reg, value)?;
    }
    e.dispatch_host_import(name)?;
    e.reg(0)
}

fn push(e: &mut Engine, thread: u64, func: u64, arg: u64, dso: u64) -> u64 {
    let prev = e.read_u64(thread + 232).unwrap();
    assert_eq!(
        invoke(e, "__cxa_thread_atexit_impl", [func, arg, dso]).unwrap(),
        0
    );
    let node = e.read_u64(thread + 232).unwrap();
    assert_ne!(node, 0);
    assert_ne!(node, prev);
    assert_eq!(
        [0, 8, 16, 24].map(|offset| e.read_u64(node + offset).unwrap()),
        [func, arg, dso, prev]
    );
    assert_eq!(invoke(e, "malloc_usable_size", [node, 0, 0]).unwrap(), 32);
    node
}

fn protected(e: &mut Engine, node: u64) {
    for (name, size) in [
        ("free", 0),
        ("realloc", 0),
        ("realloc", 16),
        ("realloc", 64),
        ("_ZdlPv", 0),
    ] {
        assert!(invoke(e, name, [node, size, 0]).is_err());
    }
    assert_eq!(invoke(e, "malloc_usable_size", [node, 0, 0]).unwrap(), 32);
}

#[test]
fn pops_before_callback_and_releases_only_after_it_returns() {
    let mut e = Engine::new().unwrap();
    let thread = tls::current_thread(&e).unwrap();
    let callback = e.words_stub(&[0xd65f_03c0]).unwrap();
    let arg = 0xabcd_1234_6789_0000;
    assert_eq!(e.read_u64(thread + 232).unwrap(), 0);
    let first = push(&mut e, thread, callback, 0, 0);
    let second = push(&mut e, thread, callback, arg, 0);
    assert!(complete(&mut e, thread, second).is_err());
    protected(&mut e, second);
    assert_eq!(pop(&mut e, thread).unwrap(), Some((second, callback, arg)));
    assert_eq!(e.read_u64(thread + 232).unwrap(), first);
    protected(&mut e, second);

    // A callback can register another destructor before its node is deleted.
    let third = push(&mut e, thread, callback, arg, 0);
    assert_ne!(third, second);
    assert!(complete(&mut e, thread + 8, second).is_err());
    complete(&mut e, thread, second).unwrap();
    assert!(complete(&mut e, thread, second).is_err());
    assert!(invoke(&mut e, "malloc_usable_size", [second, 0, 0]).is_err());
    for (node, value, next) in [(third, arg, first), (first, 0, 0)] {
        assert_eq!(pop(&mut e, thread).unwrap(), Some((node, callback, value)));
        assert_eq!(e.read_u64(thread + 232).unwrap(), next);
        protected(&mut e, node);
        complete(&mut e, thread, node).unwrap();
        assert!(invoke(&mut e, "malloc_usable_size", [node, 0, 0]).is_err());
    }
    assert_eq!(pop(&mut e, thread).unwrap(), None);
    assert!(e.pthreads.dtors.pins.is_empty());
}

#[test]
fn foreign_head_or_modified_destructor_does_not_transfer_ownership() {
    let mut e = Engine::new().unwrap();
    let thread = tls::current_thread(&e).unwrap();
    let callback = e.words_stub(&[0xd65f_03c0]).unwrap();
    let node = push(&mut e, thread, callback, 0, 0);
    // A different live allocation containing an exact copy is still foreign.
    let foreign = invoke(&mut e, "malloc", [32, 0, 0]).unwrap();
    e.write(foreign, &e.read(node, 32).unwrap()).unwrap();
    for target in [thread + 232, node, node + 8, node + 16, node + 24] {
        let saved = e.read_u64(target).unwrap();
        e.write_u64(target, foreign).unwrap();
        assert!(pop(&mut e, thread).is_err());
        assert_eq!(e.read_u64(target).unwrap(), foreign);
        e.write_u64(target, saved).unwrap();
        assert_eq!(e.read_u64(thread + 232).unwrap(), node);
        protected(&mut e, node);
    }
    invoke(&mut e, "free", [foreign, 0, 0]).unwrap();
    assert_eq!(pop(&mut e, thread).unwrap(), Some((node, callback, 0)));
    complete(&mut e, thread, node).unwrap();
}

// Minimal sectionless AArch64 ET_DYN with a single page-sized executable PT_LOAD.
fn image() -> Vec<u8> {
    let mut bytes = vec![0; 120];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (offset, value) in [(16, 3_u16), (18, 183), (52, 64), (54, 56), (56, 1)] {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [(20, 1_u32), (64, 1), (68, 5)] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [(32, 64_u64), (96, 120), (104, 4096), (112, 4096)] {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn tagged_dso_handle_is_pinned_until_the_last_callback_returns() {
    let mut e = Engine::new().unwrap();
    let thread = tls::current_thread(&e).unwrap();
    let callback = e.words_stub(&[0xd65f_03c0]).unwrap();
    elf::load(&mut e, "destructors.so", &image()).unwrap();
    let base = e.modules.last().unwrap().base;
    let dso = (base + 0x100) | 0x0b00_0000_0000_0000;
    let first = push(&mut e, thread, callback, 1, dso);
    assert_eq!(e.pthreads.dtors.pins.get(&dso).unwrap().count, 1);
    let second = push(&mut e, thread, callback, 2, dso);
    assert_eq!(e.pthreads.dtors.pins.get(&dso).unwrap().count, 2);

    // A pointer just beyond the segment cannot publish a node or change pins.
    assert!(invoke(
        &mut e,
        "__cxa_thread_atexit_impl",
        [callback, 3, base + 4096]
    )
    .is_err());
    assert_eq!(e.read_u64(thread + 232).unwrap(), second);
    assert_eq!(e.pthreads.dtors.pins.len(), 1);
    assert_eq!(pop(&mut e, thread).unwrap(), Some((second, callback, 2)));
    // A running destructor cannot redirect a pin release to a different handle.
    e.write_u64(second + 16, 0).unwrap();
    assert!(complete(&mut e, thread, second).is_err());
    assert_eq!(e.pthreads.dtors.pins.get(&dso).unwrap().count, 2);
    protected(&mut e, second);
    e.write_u64(second + 16, dso).unwrap();
    complete(&mut e, thread, second).unwrap();
    assert_eq!(pop(&mut e, thread).unwrap(), Some((first, callback, 1)));
    assert_eq!(e.pthreads.dtors.pins.get(&dso).unwrap().count, 1);
    complete(&mut e, thread, first).unwrap();
    assert!(e.pthreads.dtors.pins.is_empty());
    assert_eq!(pop(&mut e, thread).unwrap(), None);
}
