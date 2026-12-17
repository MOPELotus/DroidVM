// Android 16 bionic libc/bionic/locale.cpp and libc/include/locale.h.
// Use guest constants and addresses throughout, including the opaque locale_t.
use crate::{clocks, heap, tls, Engine, RegisterARM64};

const ALL_MASK: u64 = 0x1fbf;
const GLOBAL: u64 = u64::MAX;

fn text(e: &mut Engine, value: &str) -> u64 {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    let address = e.alloc_data(bytes.len() as u64, 1).unwrap();
    e.write(address, &bytes).unwrap();
    address
}

fn call(e: &mut Engine, name: &str, first: u64, second: u64) -> u64 {
    e.set_ret(first).unwrap();
    e.uc.reg_write(RegisterARM64::X1, second).unwrap();
    // newlocale ignores its base argument, including for a zero mask.
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    e.dispatch_host_import(name).unwrap();
    e.reg(0).unwrap()
}

fn errno(e: &Engine) -> u32 {
    let address = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(address, 4).unwrap().try_into().unwrap())
}

fn width(e: &mut Engine) -> u64 {
    call(e, "__ctype_get_mb_cur_max", 0, 0)
}

#[test]
fn accepted_names_create_independent_guest_heap_objects() {
    let mut e = Engine::new().unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    for (name, expected) in [
        ("C", 1),
        ("POSIX", 1),
        ("", 4),
        ("C.UTF-8", 4),
        ("en_US.UTF-8", 4),
    ] {
        let input = text(&mut e, name);
        // Only W0 contributes to the integer category mask.
        for mask in [0, 1 << 12, 0xffff_ffff_0000_0000 | ALL_MASK] {
            let first = call(&mut e, "newlocale", mask, input);
            assert_ne!(first, 0);
            assert_eq!(e.read_u64(first).unwrap(), expected);
            let copy = call(&mut e, "duplocale", first, 0);
            assert_ne!(copy, first);
            assert_ne!(copy, 0);
            call(&mut e, "freelocale", first, 0);
            assert!(heap::release(&mut e, first).is_err());
            assert_eq!(e.read_u64(copy).unwrap(), expected);
            call(&mut e, "freelocale", copy, 0);
            assert!(heap::release(&mut e, copy).is_err());
            assert_eq!(errno(&e), 71);
        }
    }
}

#[test]
fn mask_hole_null_name_and_unsupported_spelling_have_distinct_errors() {
    let mut e = Engine::new().unwrap();
    for mask in [1 << 6, ALL_MASK | (1 << 6), 1 << 13, 1 << 31] {
        clocks::set_errno(&mut e, 71).unwrap();
        // Invalid categories are rejected before touching the name.
        assert_eq!(call(&mut e, "newlocale", mask, u64::MAX), 0);
        assert_eq!(errno(&e), 22);
    }
    assert_eq!(call(&mut e, "newlocale", ALL_MASK, 0), 0);
    assert_eq!(errno(&e), 22);
    for category in [u64::MAX, 13] {
        assert_eq!(call(&mut e, "setlocale", category, u64::MAX), 0);
        assert_eq!(errno(&e), 22);
    }
    for name in ["c", "UTF-8", "C.utf8", "en_US", "POSIX.UTF-8", "C.UTF-8 "] {
        let input = text(&mut e, name);
        for (function, first) in [("newlocale", ALL_MASK), ("setlocale", 6)] {
            clocks::set_errno(&mut e, 71).unwrap();
            assert_eq!(call(&mut e, function, first, input), 0);
            assert_eq!(errno(&e), 2);
        }
    }
    assert_eq!(width(&mut e), 4);
}

#[test]
fn global_names_are_canonical_and_duplicates_snapshot_the_global_width() {
    let mut e = Engine::new().unwrap();
    let initial = call(&mut e, "setlocale", 6, 0);
    assert_eq!(e.read_cstr(initial).unwrap(), "C.UTF-8");
    let snapshot = call(&mut e, "duplocale", GLOBAL, 0);
    let posix = text(&mut e, "POSIX");
    let ascii = call(&mut e, "setlocale", 12, posix);
    assert_eq!(e.read_cstr(ascii).unwrap(), "C");
    assert_eq!(e.read_cstr(initial).unwrap(), "C.UTF-8");
    assert_eq!(e.read_u64(snapshot).unwrap(), 4);
    assert_eq!(width(&mut e), 1);
    for category in 0..=12 {
        assert_eq!(call(&mut e, "setlocale", category, 0), ascii);
    }
    let empty = text(&mut e, "");
    assert_eq!(call(&mut e, "setlocale", 6, empty), initial);
    assert_eq!(e.read_cstr(ascii).unwrap(), "C");
    assert_eq!(width(&mut e), 4);
    call(&mut e, "freelocale", snapshot, 0);
}

#[test]
fn uselocale_selection_is_local_while_global_changes_cross_threads() {
    let mut e = Engine::new().unwrap();
    let c = text(&mut e, "C");
    let utf = text(&mut e, "C.UTF-8");
    let local = call(&mut e, "newlocale", ALL_MASK, c);
    assert_eq!(call(&mut e, "uselocale", 0, 0), GLOBAL);
    assert_eq!(call(&mut e, "uselocale", local, 0), GLOBAL);
    assert_eq!(call(&mut e, "uselocale", 0, 0), local);
    assert_eq!(width(&mut e), 1);
    let (_, second_tp) = tls::install_test_context(&mut e, 2);
    assert_eq!(call(&mut e, "uselocale", 0, 0), GLOBAL);
    assert_eq!(width(&mut e), 4);
    call(&mut e, "setlocale", 0, c);
    let copy = call(&mut e, "duplocale", GLOBAL, 0);
    assert_eq!(e.read_u64(copy).unwrap(), 1);
    assert_eq!(call(&mut e, "uselocale", copy, 0), GLOBAL);

    e.uc.reg_write(RegisterARM64::TPIDR_EL0, crate::TLS_BASE)
        .unwrap();
    e.current_tid = 1;
    assert_eq!(call(&mut e, "uselocale", GLOBAL, 0), local);
    assert_eq!(width(&mut e), 1);
    call(&mut e, "setlocale", 6, utf);
    assert_eq!(width(&mut e), 4);
    call(&mut e, "freelocale", local, 0);

    e.uc.reg_write(RegisterARM64::TPIDR_EL0, second_tp).unwrap();
    e.current_tid = 2;
    assert_eq!(width(&mut e), 1);
    assert_eq!(call(&mut e, "uselocale", GLOBAL, 0), copy);
    assert_eq!(width(&mut e), 4);
    call(&mut e, "freelocale", copy, 0);
}

#[test]
fn lp64_lconv_has_shared_empty_string_and_unsigned_char_limits() {
    let mut e = Engine::new().unwrap();
    let p = call(&mut e, "localeconv", 0, 0);
    assert_ne!(p, 0);
    assert_eq!(p % 8, 0);
    let dot = e.read_u64(p).unwrap();
    let empty = e.read_u64(p + 8).unwrap();
    assert_eq!(e.read_cstr(dot).unwrap(), ".");
    assert_eq!(e.read_cstr(empty).unwrap(), "");
    for index in 1..10 {
        assert_eq!(e.read_u64(p + index * 8).unwrap(), empty);
    }
    // AArch64 Android Clang defines __CHAR_UNSIGNED__. LP64 tail padding is zero-initialized.
    assert_eq!(e.read(p + 80, 14).unwrap(), [u8::MAX; 14]);
    assert_eq!(e.read(p + 94, 2).unwrap(), [0; 2]);
    let name = text(&mut e, "POSIX");
    call(&mut e, "setlocale", 6, name);
    assert_eq!(call(&mut e, "localeconv", 0, 0), p);
    tls::install_test_context(&mut e, 2);
    assert_eq!(call(&mut e, "localeconv", 0, 0), p);
    assert_eq!(e.read_u64(p + 8).unwrap(), empty);
}
