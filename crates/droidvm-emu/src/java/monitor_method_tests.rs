//! Android 16 `Object.java` and ART `monitor.cc` via JNI `CallVoidMethod{,V,A}`.
use super::values::Value;
use crate::{jni, strings, Engine};

fn call(e: &mut Engine, slot: u32, args: &[u64]) -> u64 {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    for (index, &arg) in args.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32 + 1), arg).unwrap();
    }
    jni::call(e, slot).unwrap();
    e.reg(0).unwrap()
}

pub(super) fn lookup(e: &mut Engine, name: &str, descriptor: &str) -> u64 {
    let class = e.intern_class("java/lang/Object").unwrap();
    let [method, signature] = [name, descriptor].map(|text| {
        let bytes = format!("{text}\0");
        let addr = e.alloc_data(bytes.len() as u64, 8).unwrap();
        e.write(addr, bytes.as_bytes()).unwrap();
        addr
    });
    let args = [class, method, signature];
    let id = call(e, 33, &args);
    assert_ne!(id, 0, "{name}{descriptor}");
    assert_eq!(call(e, 33, &args), id);
    assert_eq!(jni::pending(e), None);
    id
}

fn fixture() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Value::Reference(lock) = e.java_instances.values[&main].fields[&key] else {
        panic!("expected Thread.lock");
    };
    let handle = call(&mut e, 25, &[lock]);
    assert_eq!(jni::resolve_reference(&e, handle).unwrap(), lock);
    (e, handle)
}

fn check_exception(e: &mut Engine, class: &str, expected: &str) {
    let thrown = jni::pending(e).unwrap();
    let exception = &e.java_instances.values[&thrown];
    assert_eq!(exception.class, class);
    let key = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    );
    let Value::Reference(message) = exception.fields[&key] else {
        panic!("expected Throwable.detailMessage");
    };
    assert_eq!(
        String::from_utf16(&strings::contents(e, message).unwrap()).unwrap(),
        expected
    );
    call(e, 17, &[]);
    assert_eq!(jni::pending(e), None);
}

#[test]
fn notify_and_notify_all_require_ownership_and_preserve_recursion() {
    let (mut e, lock) = fixture();
    let notify = lookup(&mut e, "notify", "()V");
    let all = lookup(&mut e, "notifyAll", "()V");
    assert_ne!(notify, all);
    for id in [notify, all] {
        for slot in 61..=63 {
            call(&mut e, slot, &[lock, id, 0]);
            // ART DoNotify shares the unlocked branch for both methods.
            check_exception(
                &mut e,
                "java/lang/IllegalMonitorStateException",
                "object not locked by thread before notify()",
            );
            assert_eq!(call(&mut e, 217, &[lock]), 0);
            assert_eq!(call(&mut e, 217, &[lock]), 0);
            call(&mut e, slot, &[lock, id, 0]);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(call(&mut e, 218, &[lock]), 0);
            assert_eq!(call(&mut e, 218, &[lock]), 0);
        }
    }
}

#[test]
fn wait_overloads_have_distinct_stable_method_ids() {
    let (mut e, _) = fixture();
    let [zero, millis, nanos] = ["()V", "(J)V", "(JI)V"].map(|sig| lookup(&mut e, "wait", sig));
    assert_ne!(zero, millis);
    assert_ne!(zero, nanos);
    assert_ne!(millis, nanos);
}

#[test]
fn wait_checks_owner_before_timeout_and_invalid_arguments_keep_the_lock() {
    let (mut e, lock) = fixture();
    let wait = lookup(&mut e, "wait", "(JI)V");
    call(&mut e, 61, &[lock, wait, u64::MAX, 0]);
    check_exception(
        &mut e,
        "java/lang/IllegalMonitorStateException",
        "object not locked by thread before wait()",
    );
    assert_eq!(call(&mut e, 217, &[lock]), 0);
    // A stack-only AAPCS64 va_list and a jvalue array can share these two slots.
    let args = e.alloc_data(16, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    let saved = e.read(list, 32).unwrap();
    for (ms, ns) in [(i64::MIN, 0_i32), (0, -1), (1_i64 << 33, 1_000_000)] {
        let millis = ms as u64;
        let nanos = 0xa5a5_a5a5_0000_0000 | u64::from(ns as u32);
        e.write_u64(args, millis).unwrap();
        e.write_u64(args + 8, nanos).unwrap();
        for (slot, x3) in [(61, millis), (62, list), (63, args)] {
            call(&mut e, slot, &[lock, wait, x3, nanos]);
            check_exception(
                &mut e,
                "java/lang/IllegalArgumentException",
                &format!("timeout arguments out of range: ms={ms} ns={ns}"),
            );
            assert_eq!(e.read(list, 32).unwrap(), saved);
        }
    }
    assert_eq!(call(&mut e, 218, &[lock]), 0);
}
