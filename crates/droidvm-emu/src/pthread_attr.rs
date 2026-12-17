//! Android 16 `AArch64` attribute storage. This does not create or schedule threads.
//! Source hashes and page-size assumptions: profiles/android-36/pthread-attributes.json.
use crate::{libc_memory, Engine, Error};

pub(crate) const SIZE: usize = 56;
pub(crate) const MIN_STACK: u64 = 16384;
pub(crate) const DEFAULT_STACK: u64 = 1024 * 1024 - 32 * 1024;
// Modern AArch64 bionic has no PAGE_SIZE macro: max_android_page_size() is 16 KiB,
// independently of the runtime page size used to validate user-supplied stacks.
pub(crate) const DEFAULT_GUARD: u64 = 16384;
pub(crate) const DETACHED: u32 = 1;
pub(crate) const INHERIT: u32 = 4;
pub(crate) const EXPLICIT: u32 = 8;

pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "pthread_attr_init"
            | "pthread_attr_destroy"
            | "pthread_attr_setinheritsched"
            | "pthread_attr_getinheritsched"
            | "pthread_attr_setdetachstate"
            | "pthread_attr_getdetachstate"
            | "pthread_attr_setschedpolicy"
            | "pthread_attr_getschedpolicy"
            | "pthread_attr_setschedparam"
            | "pthread_attr_getschedparam"
            | "pthread_attr_setstacksize"
            | "pthread_attr_getstacksize"
            | "pthread_attr_setstack"
            | "pthread_attr_getstack"
            | "pthread_attr_setguardsize"
            | "pthread_attr_getguardsize"
            | "pthread_attr_setscope"
            | "pthread_attr_getscope"
    )
}
fn at(base: u64, offset: u64) -> Result<u64, Error> {
    base.checked_add(offset)
        .ok_or_else(|| Error::Allocation("pthread attribute address overflow".into()))
}
fn load32(e: &Engine, base: u64, offset: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        libc_memory::read(e, at(base, offset)?, 4)?
            .try_into()
            .unwrap(),
    ))
}
fn load64(e: &Engine, base: u64, offset: u64) -> Result<u64, Error> {
    Ok(u64::from_le_bytes(
        libc_memory::read(e, at(base, offset)?, 8)?
            .try_into()
            .unwrap(),
    ))
}
fn store32(e: &mut Engine, base: u64, offset: u64, value: u32) -> Result<(), Error> {
    libc_memory::write(e, at(base, offset)?, &value.to_le_bytes())
}
fn store64(e: &mut Engine, base: u64, offset: u64, value: u64) -> Result<(), Error> {
    libc_memory::write(e, at(base, offset)?, &value.to_le_bytes())
}
pub(crate) fn initialize(e: &mut Engine, a: u64) -> Result<(), Error> {
    store32(e, a, 0, 0)?;
    store64(e, a, 8, 0)?;
    store64(e, a, 16, DEFAULT_STACK)?;
    store64(e, a, 24, DEFAULT_GUARD)?;
    store32(e, a, 32, 0)?;
    store32(e, a, 36, 0)
}
pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    let a = e.reg(0)?;
    let b = e.reg(1)?;
    match name {
        "pthread_attr_init" => {
            // The source initializes members, not padding or __reserved.
            initialize(e, a)?;
        }
        "pthread_attr_destroy" => libc_memory::write(e, a, &[0x42; SIZE])?,
        "pthread_attr_setinheritsched" | "pthread_attr_setdetachstate" => {
            // int arguments use W registers. Reject before touching attr, like bionic.
            let value = b as u32;
            if value > 1 {
                return e.set_ret(22);
            }
            let flags = load32(e, a, 0)?;
            let flags = if name == "pthread_attr_setdetachstate" {
                if value == 1 {
                    flags | DETACHED
                } else {
                    flags & !DETACHED
                }
            } else if value == 1 {
                (flags | INHERIT) & !EXPLICIT
            } else {
                (flags | EXPLICIT) & !INHERIT
            };
            store32(e, a, 0, flags)?;
        }
        "pthread_attr_getinheritsched" | "pthread_attr_getdetachstate" => {
            let flags = load32(e, a, 0)?;
            let value = if name == "pthread_attr_getdetachstate" {
                u32::from(flags & DETACHED != 0)
            } else if flags & INHERIT != 0 {
                1
            } else if flags & EXPLICIT != 0 {
                0
            } else {
                u32::from(load32(e, a, 32)? == 0)
            };
            store32(e, b, 0, value)?;
        }
        "pthread_attr_setschedpolicy" => store32(e, a, 32, b as u32)?,
        "pthread_attr_getschedpolicy" => {
            let value = load32(e, a, 32)?;
            store32(e, b, 0, value)?;
        }
        "pthread_attr_setschedparam" => {
            let priority = load32(e, b, 0)?;
            store32(e, a, 36, priority)?;
        }
        "pthread_attr_getschedparam" => {
            let priority = load32(e, a, 36)?;
            store32(e, b, 0, priority)?;
        }
        "pthread_attr_setstacksize" => {
            if b < MIN_STACK {
                return e.set_ret(22);
            }
            store64(e, a, 16, b)?;
        }
        "pthread_attr_getstacksize" => {
            let size = load64(e, a, 16)?;
            store64(e, b, 0, size)?;
        }
        "pthread_attr_setstack" => {
            let size = e.reg(2)?;
            if size < MIN_STACK || size & (crate::PAGE - 1) != 0 || b & (crate::PAGE - 1) != 0 {
                return e.set_ret(22);
            }
            // This API stores an opaque pointer; mapping/overflow checks belong to creation.
            store64(e, a, 8, b)?;
            store64(e, a, 16, size)?;
        }
        "pthread_attr_getstack" => {
            let out_size = e.reg(2)?;
            let base = load64(e, a, 8)?;
            store64(e, b, 0, base)?;
            // Preserve the source's ordered loads/stores (including aliased output).
            let size = load64(e, a, 16)?;
            store64(e, out_size, 0, size)?;
        }
        "pthread_attr_setguardsize" => store64(e, a, 24, b)?,
        "pthread_attr_getguardsize" => {
            let size = load64(e, a, 24)?;
            store64(e, b, 0, size)?;
        }
        "pthread_attr_setscope" => {
            return e.set_ret(match b as u32 {
                0 => 0,
                1 => 95,
                _ => 22,
            })
        }
        "pthread_attr_getscope" => store32(e, b, 0, 0)?,
        _ => return Err(Error::UnsupportedImport(name.into())),
    }
    e.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    fn invoke(e: &mut Engine, name: &str, args: [u64; 3]) -> Result<u64, Error> {
        for (i, value) in args.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
        }
        call(e, name)?;
        e.reg(0)
    }
    fn fixture() -> (Engine, u64, u64) {
        let mut e = Engine::new().unwrap();
        let a = e.alloc_data(72, 8).unwrap();
        e.write(a, &[0xcc; 72]).unwrap();
        invoke(&mut e, "pthread_attr_init", [a, 0, 0]).unwrap();
        (e, a, a + 56)
    }
    #[test]
    fn defaults_preserve_padding_reserved_bytes_and_destroy_poisons_exactly_56_bytes() {
        let (mut e, a, out) = fixture();
        assert_eq!(load32(&e, a, 0).unwrap(), 0);
        assert_eq!(load64(&e, a, 8).unwrap(), 0);
        assert_eq!(load64(&e, a, 16).unwrap(), 1_015_808);
        assert_eq!(load64(&e, a, 24).unwrap(), 16384);
        assert_eq!(load64(&e, a, 32).unwrap(), 0);
        assert_eq!(e.read(a + 4, 4).unwrap(), [0xcc; 4]);
        assert_eq!(e.read(a + 40, 16).unwrap(), [0xcc; 16]);
        invoke(&mut e, "pthread_attr_destroy", [a, 0, 0]).unwrap();
        assert_eq!(e.read(a, 56).unwrap(), [0x42; 56]);
        assert_eq!(e.read(out, 16).unwrap(), [0xcc; 16]);
    }
    #[test]
    fn flags_and_historical_scheduling_fallback_use_int_width_and_keep_unrelated_bits() {
        let (mut e, a, out) = fixture();
        store32(&mut e, a, 0, 0xa000_0002).unwrap();
        for (policy, expected) in [(0, 1), (3, 0), (u64::from(u32::MAX), 0)] {
            invoke(&mut e, "pthread_attr_setschedpolicy", [a, policy, 0]).unwrap();
            invoke(&mut e, "pthread_attr_getinheritsched", [a, out, 0]).unwrap();
            assert_eq!(load32(&e, out, 0).unwrap(), expected);
        }
        for (value, bits) in [(1, INHERIT), (0, EXPLICIT)] {
            invoke(&mut e, "pthread_attr_setinheritsched", [a, value, 0]).unwrap();
            assert_eq!(load32(&e, a, 0).unwrap(), 0xa000_0002 | bits);
            invoke(&mut e, "pthread_attr_getinheritsched", [a, out, 0]).unwrap();
            assert_eq!(load32(&e, out, 0).unwrap(), value as u32);
        }
        invoke(
            &mut e,
            "pthread_attr_setdetachstate",
            [a, 0xffff_ffff_0000_0001, 0],
        )
        .unwrap();
        invoke(&mut e, "pthread_attr_getdetachstate", [a, out, 0]).unwrap();
        assert_eq!(load32(&e, out, 0).unwrap(), 1);
        assert_eq!(e.read(out + 4, 4).unwrap(), [0xcc; 4]);
        let before = e.read(a, 56).unwrap();
        assert_eq!(
            invoke(&mut e, "pthread_attr_setdetachstate", [a, 2, 0]).unwrap(),
            22
        );
        assert_eq!(e.read(a, 56).unwrap(), before);
        assert_eq!(
            invoke(&mut e, "pthread_attr_setinheritsched", [0, u64::MAX, 0]).unwrap(),
            22
        );
    }
    #[test]
    fn stack_rules_distinguish_size_only_from_page_aligned_stack_and_preserve_opaque_values() {
        let (mut e, a, out) = fixture();
        assert_eq!(
            invoke(&mut e, "pthread_attr_setstacksize", [a, 16383, 0]).unwrap(),
            22
        );
        invoke(&mut e, "pthread_attr_setstacksize", [a, 16385, 0]).unwrap();
        invoke(&mut e, "pthread_attr_getstacksize", [a, out, 0]).unwrap();
        assert_eq!(load64(&e, out, 0).unwrap(), 16385);
        for (base, size) in [(0x1001, 16384), (0x1000, 16385), (0, 4096)] {
            let before = e.read(a, 56).unwrap();
            assert_eq!(
                invoke(&mut e, "pthread_attr_setstack", [a, base, size]).unwrap(),
                22
            );
            assert_eq!(e.read(a, 56).unwrap(), before);
        }
        invoke(
            &mut e,
            "pthread_attr_setstack",
            [a, 0xffff_ffff_ffff_f000, 16384],
        )
        .unwrap();
        invoke(&mut e, "pthread_attr_getstack", [a, out, out + 8]).unwrap();
        assert_eq!(load64(&e, out, 0).unwrap(), 0xffff_ffff_ffff_f000);
        assert_eq!(load64(&e, out, 8).unwrap(), 16384);
        // Aliasing an output with stack_size observes the first store before its load.
        invoke(&mut e, "pthread_attr_getstack", [a, a + 16, out]).unwrap();
        assert_eq!(load64(&e, out, 0).unwrap(), 0xffff_ffff_ffff_f000);
        invoke(&mut e, "pthread_attr_setguardsize", [a, u64::MAX, 0]).unwrap();
        invoke(&mut e, "pthread_attr_getguardsize", [a, out, 0]).unwrap();
        assert_eq!(load64(&e, out, 0).unwrap(), u64::MAX);
    }
    #[test]
    fn scheduling_storage_scope_errors_and_errno_are_not_host_scheduling() {
        let (mut e, a, out) = fixture();
        crate::clocks::set_errno(&mut e, 77).unwrap();
        let errno = crate::clocks::errno_cell(&e).unwrap();
        store32(&mut e, out, 0, 0xffff_fffe).unwrap();
        invoke(&mut e, "pthread_attr_setschedparam", [a, out, 0]).unwrap();
        invoke(&mut e, "pthread_attr_getschedparam", [a, out + 8, 0]).unwrap();
        assert_eq!(load32(&e, out, 8).unwrap(), 0xffff_fffe);
        assert_eq!(e.read(out + 12, 4).unwrap(), [0xcc; 4]);
        invoke(&mut e, "pthread_attr_setschedpolicy", [a, u64::MAX, 0]).unwrap();
        invoke(&mut e, "pthread_attr_getschedpolicy", [a, out, 0]).unwrap();
        assert_eq!(load32(&e, out, 0).unwrap(), u32::MAX);
        for (value, expected) in [(0, 0), (1, 95), (2, 22)] {
            assert_eq!(
                invoke(&mut e, "pthread_attr_setscope", [0, value, 0]).unwrap(),
                expected
            );
        }
        invoke(&mut e, "pthread_attr_getscope", [0, out, 0]).unwrap();
        assert_eq!(load32(&e, out, 0).unwrap(), 0);
        assert_eq!(e.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }
    #[test]
    fn access_checks_touch_only_the_required_members_and_output_widths() {
        let (mut e, a, out) = fixture();
        let readonly = 0x7900_0000;
        e.uc.mem_map(readonly, crate::PAGE, Prot::READ).unwrap();
        assert!(matches!(
            invoke(&mut e, "pthread_attr_getguardsize", [a, readonly, 0]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert!(matches!(
            invoke(&mut e, "pthread_attr_destroy", [readonly, 0, 0]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert!(matches!(
            invoke(&mut e, "pthread_attr_getstacksize", [0, out, 0]),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        // A one-field getter must not read reserved bytes or the rest of the structure.
        let last = readonly + crate::PAGE - 8;
        e.uc.mem_write(last, &123_u64.to_le_bytes()).unwrap();
        invoke(&mut e, "pthread_attr_getstacksize", [last - 16, out, 0]).unwrap();
        assert_eq!(load64(&e, out, 0).unwrap(), 123);
    }
    #[test]
    fn arm64_imports_write_native_attributes_and_return_success_after_real_stores() {
        let (mut e, a, _) = fixture();
        for (r, name) in [
            (RegisterARM64::X20, "pthread_attr_init"),
            (RegisterARM64::X21, "pthread_attr_setstacksize"),
        ] {
            let pointer = e.import_stub(name).unwrap();
            e.uc.reg_write(r, pointer).unwrap();
        }
        e.uc.reg_write(RegisterARM64::X23, a).unwrap();
        let base = e
            .words_stub(&[
                0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
                0xaa17_03e0,
                0xd63f_0280, // mov x0,x23; blr x20
                0xaa00_03fa, // mov x26,x0
                0xaa17_03e0,
                0xd288_0001,
                0xd63f_02a0, // x0=attr; x1=16384; blr x21
                0xaa00_03fb, // mov x27,x0
                0xd280_00c0,
                0xf2a0_0020, // JNI 1.6
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap();
        e.export("JNI_OnLoad", base);
        e.run_onload(&Module {
            name: "attr.so".into(),
            base,
            size: 48,
        })
        .unwrap();
        assert_eq!(e.uc.reg_read(RegisterARM64::X26).unwrap(), 0);
        assert_eq!(e.uc.reg_read(RegisterARM64::X27).unwrap(), 0);
        assert_eq!(load64(&e, a, 16).unwrap(), 16384);
    }
}
