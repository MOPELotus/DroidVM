// Android 16 bionic getauxval.cpp and Linux arm64 UAPI auxvec.h/hwcap.h.
// Keep the guest ABI numbers independent of the implementation.
use crate::{clocks, tls, Engine, Module, RegisterARM64, PAGE};

fn lookup(e: &mut Engine, tag: u64) -> u64 {
    e.set_ret(tag).unwrap();
    e.dispatch_host_import("getauxval").unwrap();
    e.reg(0).unwrap()
}

fn errno(e: &Engine) -> u32 {
    let cell = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(cell, 4).unwrap().try_into().unwrap())
}

#[test]
fn present_zero_and_absent_entries_have_distinct_thread_errno_effects() {
    let mut e = Engine::new().unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    assert_eq!(lookup(&mut e, 26), 0); // AT_HWCAP2 exists even when empty
    assert_eq!(errno(&e), 71);
    let main = clocks::errno_cell(&e).unwrap();
    tls::install_test_context(&mut e, 2);
    for tag in [0, (1_u64 << 32) | 16, u64::MAX] {
        clocks::set_errno(&mut e, 71).unwrap();
        assert_eq!(lookup(&mut e, tag), 0);
        assert_eq!(errno(&e), 2); // ENOENT
        assert_eq!(lookup(&mut e, 6), PAGE);
        assert_eq!(errno(&e), 2);
    }
    assert_eq!(e.read(main, 4).unwrap(), 71_u32.to_le_bytes());
}

#[test]
fn platform_and_random_use_stable_guest_storage_shared_across_threads() {
    let mut e = Engine::new().unwrap();
    let platform = lookup(&mut e, 15);
    let random = lookup(&mut e, 25);
    assert_ne!(platform, random);
    assert_eq!(e.read_cstr(platform).unwrap(), "aarch64");
    let initial = e.read(random, 16).unwrap();
    tls::install_test_context(&mut e, 2);
    assert_eq!(lookup(&mut e, 15), platform);
    assert_eq!(lookup(&mut e, 25), random);
    // Do not include guest entropy in a failure message.
    assert!(e.read(random, 16).unwrap().iter().eq(&initial));
}

#[test]
fn arm64_guest_reads_a72_capabilities_and_zero_extension_word() {
    let mut e = Engine::new().unwrap();
    let function = e.import_stub("getauxval").unwrap();
    let output = e.alloc_data(16, 8).unwrap();
    e.write(output, &[0xff; 16]).unwrap();
    e.uc.reg_write(RegisterARM64::X20, function).unwrap();
    e.uc.reg_write(RegisterARM64::X21, output).unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    let words = [
        0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
        0xd280_0200, // mov x0,#16
        0xd63f_0280, // blr x20
        0xf900_02a0, // str x0,[x21]
        0xd280_0340, // mov x0,#26
        0xd63f_0280, // blr x20
        0xf900_06a0, // str x0,[x21,#8]
        0xd280_00c0, // JNI 1.6
        0xf2a0_0020,
        0xa8c1_7bfd,
        0xd65f_03c0,
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "auxv.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    let caps = e.read_u64(output).unwrap();
    // FP, ASIMD, AES, PMULL, SHA1, SHA2, CRC32. The A72 lacks LSE.
    assert_eq!(caps & 0xfb, 0xfb);
    assert_eq!(caps & (1 << 8), 0);
    assert_eq!(e.read_u64(output + 8).unwrap(), 0);
    assert_eq!(errno(&e), 71);
}
