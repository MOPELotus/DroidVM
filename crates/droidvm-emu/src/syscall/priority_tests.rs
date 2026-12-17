//! Android arm64 getpriority returns a nice value only through the named libc wrapper.
use crate::{clocks, Engine, Error, Module, RegisterARM64};

const GETPRIORITY: u64 = 141;
const HIGH: u64 = 0xabcd_1234_0000_0000;
const SENTINEL: u32 = 71;

fn errno(e: &Engine) -> u32 {
    let address = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(address, 4).unwrap().try_into().unwrap())
}

fn wrapper(e: &mut Engine, name: &str, which: u64, who: u64) -> Result<u64, Error> {
    let args = match name {
        "getpriority" => [which, who, u64::MAX],
        "syscall" => [GETPRIORITY, which, who],
        _ => unreachable!(),
    };
    for (i, value) in args.into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), value)?;
    }
    e.dispatch_host_import(name)?;
    e.reg(0)
}

fn svc(e: &mut Engine, which: u64, who: u64) -> Result<i64, Error> {
    e.uc.reg_write(RegisterARM64::X20, which).unwrap();
    e.uc.reg_write(RegisterARM64::X21, who).unwrap();
    let words = [
        0xaa14_03e0, // mov x0,x20
        0xaa15_03e1, // mov x1,x21
        0xd280_11a8, // mov x8,#141
        0xd400_0001, // svc #0
        0xaa00_03f3, // mov x19,x0
        0xd280_00c0, // return JNI_VERSION_1_6
        0xf2a0_0020,
        0xd65f_03c0,
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "priority.so".into(),
        base,
        size: words.len() as u64 * 4,
    })?;
    Ok(e.reg(19)? as i64)
}

#[test]
fn current_priority_uses_low_words_and_success_preserves_errno_even_for_minus_one() {
    let mut e = Engine::new().unwrap();
    let tid = u64::from(e.current_tid);
    for (nice, who) in [(-1, 0), (-1, tid), (-20, HIGH | tid), (19, HIGH)] {
        e.pthreads.main_nice = nice;
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        let encoded = 20 - i64::from(nice);
        assert_eq!(
            wrapper(&mut e, "getpriority", HIGH, who).unwrap() as i32,
            i32::from(nice)
        );
        assert_eq!(errno(&e), SENTINEL);
        assert_eq!(
            wrapper(&mut e, "syscall", HIGH, who).unwrap() as i64,
            encoded
        );
        assert_eq!(errno(&e), SENTINEL);
        assert_eq!(svc(&mut e, HIGH, who).unwrap(), encoded);
        assert_eq!(errno(&e), SENTINEL);
    }
}

#[test]
fn missing_task_and_invalid_selector_only_set_errno_through_wrappers() {
    let mut e = Engine::new().unwrap();
    for (which, who, code) in [(0, u64::MAX, 3_u32), (HIGH | 3, u64::MAX, 22)] {
        for name in ["getpriority", "syscall"] {
            clocks::set_errno(&mut e, SENTINEL).unwrap();
            assert_eq!(wrapper(&mut e, name, which, who).unwrap(), u64::MAX);
            assert_eq!(errno(&e), code);
        }
        clocks::set_errno(&mut e, SENTINEL).unwrap();
        assert_eq!(svc(&mut e, which, who).unwrap(), -i64::from(code));
        assert_eq!(errno(&e), SENTINEL);
    }
}

#[test]
fn unsupported_group_and_user_queries_do_not_return_the_current_nice() {
    let mut e = Engine::new().unwrap();
    for which in [1, 2] {
        for name in ["getpriority", "syscall"] {
            assert!(wrapper(&mut e, name, which, 0).is_err());
        }
        assert!(svc(&mut e, which, 0).is_err());
    }
}
