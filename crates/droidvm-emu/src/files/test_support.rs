//! Shared guest file ABI fixtures. Execute SVC with up to four arguments.
use crate::{clocks, Engine, Module};

pub(super) fn errno(e: &Engine) -> u32 {
    let slot = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(slot, 4).unwrap().try_into().unwrap())
}

pub(super) fn wrapper(e: &mut Engine, name: &str, args: &[u64]) -> u64 {
    for (i, &value) in args.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
    }
    e.dispatch_host_import(name).unwrap();
    e.reg(0).unwrap()
}

pub(super) fn raw<const N: usize>(e: &mut Engine, number: u16, args: [u64; N]) -> u64 {
    assert!(N <= 4);
    e.uc.reg_write(crate::reg_x(23), 0).unwrap();
    let original_errno = errno(e);
    for (i, value) in args.into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(20 + i as u32), value).unwrap();
    }
    let words = [
        0xaa14_03e0,                            // mov x0,x20
        0xaa15_03e1,                            // mov x1,x21
        0xaa16_03e2,                            // mov x2,x22
        0xaa17_03e3,                            // mov x3,x23
        0xd280_0008 | (u32::from(number) << 5), // mov x8,#nr
        0xd400_0001,                            // svc #0
        0xaa00_03f3,                            // mov x19,x0
        0xd280_00c0,                            // return JNI_VERSION_1_6
        0xf2a0_0020,
        0xd65f_03c0,
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "fd.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    assert_eq!(errno(e), original_errno);
    e.reg(19).unwrap()
}
