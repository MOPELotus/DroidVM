use super::super::file_jni_tests::call;
fn string(e: &mut Engine, s: &str) -> u64 {
    let p = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
    e.write(p, format!("{s}\0").as_bytes()).unwrap();
    p
}
fn lookup(e: &mut Engine, class: u64, n: &str, d: &str) -> u64 {
    let name = string(e, n);
    let desc = string(e, d);
    call(e, 113, &[class, name, desc])
}
use crate::{java::bootstrap::binder, jni, Engine, Error};
use std::time::Duration;

fn engine() -> Engine {
    let mut e = Engine::new().unwrap();
    e.configure_clock(Duration::ZERO, Duration::ZERO).unwrap();
    jni::start_main(&mut e).unwrap();
    e
}

#[test]
fn nested_tokens_survive_jni_and_restore_negative_pid_without_mutating_process() {
    let mut e = engine();
    let name = string(&mut e, binder::OWNER);
    let class = call(&mut e, 6, &[name]);
    let clear = lookup(&mut e, class, "clearCallingIdentity", "()J");
    let restore = lookup(&mut e, class, "restoreCallingIdentity", "(J)V");
    let uid = lookup(&mut e, class, "getCallingUid", "()I");
    let pid = lookup(&mut e, class, "getCallingPid", "()I");
    let checked = lookup(&mut e, class, "getCallingUidOrThrow", "()I");
    assert!(matches!(
        binder::clear_calling_identity(&mut e),
        Err(Error::DeviceProfile(_))
    ));
    e.configure_application_uid(1_010_123).unwrap();
    e.process_id = 47;
    let initial = (1_010_123_u64 << 32) | 0x2f;
    assert_eq!(call(&mut e, 132, &[class, clear]), initial);
    assert_eq!(call(&mut e, 129, &[class, checked]), 1_010_123);
    assert_eq!(
        binder::clear_calling_identity(&mut e).unwrap(),
        initial | (1 << 30)
    );
    for token in [0xffff_fffe_bfff_ffff, 0xffff_fffe_ffff_ffff] {
        call(&mut e, 141, &[class, restore, token]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(call(&mut e, 129, &[class, uid]) as u32, 0xffff_fffe);
        assert_eq!(call(&mut e, 129, &[class, pid]) as u32, u32::MAX);
        assert_eq!(call(&mut e, 132, &[class, clear]), token);
        assert_eq!(call(&mut e, 129, &[class, pid]), 47);
        assert_eq!(call(&mut e, 129, &[class, uid]), 1_010_123);
    }
    call(&mut e, 141, &[class, restore, initial]);
    assert_eq!(call(&mut e, 129, &[class, checked]), 0);
    let exception = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&exception].class,
        "java/lang/IllegalStateException"
    );
}

#[test]
fn guest_pthread_starts_without_creators_explicit_identity() {
    let mut e = engine();
    e.configure_application_uid(10_123).unwrap();
    let initial = binder::clear_calling_identity(&mut e).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    e.import_stub("pthread_create").unwrap();
    for (index, value) in [out, 0, 0x4000, 0].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
    }
    e.dispatch_host_import("pthread_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    crate::pthread::start(&mut e).unwrap();
    assert_eq!(binder::clear_calling_identity(&mut e).unwrap(), initial);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(
        binder::clear_calling_identity(&mut e).unwrap(),
        initial | (1 << 30)
    );
}
