//! Android 16 ART `jni_internal.cc` lines 2744–2771.
use super::values::Value;
use crate::{jni, Engine, RegisterARM64};

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Value::Reference(lock) = e.java_instances.values[&main].fields[&key] else {
        panic!("expected Thread.lock");
    };
    assert_ne!(lock, 0);
    (e, env, lock)
}

fn word(e: &Engine, lock: u64) -> i32 {
    let key = (
        "java/lang/Object".into(),
        "shadow$_monitor_".into(),
        "I".into(),
    );
    let Value::Int(value) = e.java_instances.values[&lock].fields[&key] else {
        panic!("expected ART lock word");
    };
    value
}

fn call(e: &mut Engine, env: u64, slot: u32, object: u64) -> u64 {
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::call(e, slot).unwrap();
    e.reg(0).unwrap()
}

#[test]
fn recursive_monitor_follows_object_identity_across_local_and_global_handles() {
    let (mut e, env, lock) = fixture();
    let first = call(&mut e, env, 25, lock);
    let global = call(&mut e, env, 21, first);
    let second = call(&mut e, env, 25, global);
    assert_ne!(first, second);
    assert_ne!(global, second);
    for handle in [first, global, second] {
        assert_ne!(handle, lock);
        assert_eq!(jni::resolve_reference(&e, handle).unwrap(), lock);
    }
    assert_eq!(word(&e, lock), 0);
    assert_eq!(call(&mut e, env, 217, first), 0);
    assert_eq!(word(&e, lock), 1);
    call(&mut e, env, 23, first);
    assert!(jni::resolve_reference(&e, first).is_err());
    assert_eq!(word(&e, lock), 1);
    assert_eq!(call(&mut e, env, 217, global), 0);
    assert_eq!(word(&e, lock), 65_537);
    assert_eq!(call(&mut e, env, 218, second), 0);
    assert_eq!(word(&e, lock), 1);
    let replacement = call(&mut e, env, 21, second);
    call(&mut e, env, 22, global);
    assert!(jni::resolve_reference(&e, global).is_err());
    assert_eq!(word(&e, lock), 1);
    assert_eq!(call(&mut e, env, 218, replacement), 0);
    assert_eq!(word(&e, lock), 0);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn monitor_exit_unlocks_before_reporting_a_pending_exception() {
    let (mut e, env, lock) = fixture();
    let handle = call(&mut e, env, 25, lock);
    assert_eq!(call(&mut e, env, 217, handle), 0);
    assert_eq!(word(&e, lock), 1);
    let class = e.intern_class("java/lang/NoSuchMethodError").unwrap();
    assert_eq!(call(&mut e, env, 14, class), 0);
    let exception = jni::pending(&e).unwrap();
    assert_eq!(call(&mut e, env, 218, handle) as i32, -1);
    assert_eq!(word(&e, lock), 0);
    assert_eq!(jni::pending(&e), Some(exception));
    call(&mut e, env, 17, 0);
    assert_eq!(call(&mut e, env, 217, handle), 0);
    assert_eq!(call(&mut e, env, 218, handle), 0);
    assert_eq!(word(&e, lock), 0);
}

pub(super) fn attach_child(e: &mut Engine, args: u64) -> u64 {
    let out = e.alloc_data(8, 8).unwrap();
    e.import_stub("pthread_create").unwrap();
    for (index, value) in [out, 0, 0x4000, 0].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
    }
    e.dispatch_host_import("pthread_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    crate::pthread::start(e).unwrap();
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, args).unwrap();
    jni::jvm_call(e, 4).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    e.read_u64(out).unwrap()
}

#[test]
fn failed_detach_restores_recursion_and_retry_releases_only_child_monitors() {
    let (mut e, main_env, main_lock) = fixture();
    let main_handle = call(&mut e, main_env, 25, main_lock);
    assert_eq!(call(&mut e, main_env, 217, main_handle), 0);
    let group = super::thread_group::main_group(&mut e).unwrap();
    let env = attach_child(&mut e, 0);
    let child = jni::current_peer(&e).unwrap();
    let object_field = |name: &str| {
        let key = (
            "java/lang/Thread".into(),
            name.into(),
            "Ljava/lang/Object;".into(),
        );
        let Value::Reference(id) = e.java_instances.values[&child.0].fields[&key] else {
            panic!("expected Thread.{name}");
        };
        id
    };
    let lock = object_field("lock");
    let other = object_field("blockerLock");
    let a = call(&mut e, env, 25, lock);
    let b = call(&mut e, env, 25, other);
    for handle in [a, b, a, b, a] {
        assert_eq!(call(&mut e, env, 217, handle), 0);
    }
    let check_held = |e: &Engine| {
        assert_eq!(word(e, lock), 0x2_0002);
        assert_eq!(word(e, other), 0x1_0002);
        assert_eq!(word(e, main_lock), 1);
    };
    check_held(&e);
    let set_destroyed = |e: &mut Engine, destroyed| {
        let key = (
            "java/lang/ThreadGroup".into(),
            "destroyed".into(),
            "Z".into(),
        );
        *e.java_instances
            .values
            .get_mut(&group)
            .unwrap()
            .fields
            .get_mut(&key)
            .unwrap() = Value::Boolean(destroyed);
    };
    set_destroyed(&mut e, true);
    e.set_ret(e.jvm).unwrap();
    assert!(matches!(
        jni::jvm_call(&mut e, 5),
        Err(crate::Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(jni::current_peer(&e).unwrap(), child);
    check_held(&e);
    assert_eq!(call(&mut e, env, 218, a), 0);
    assert_eq!(word(&e, lock), 0x1_0002);
    assert_eq!(call(&mut e, env, 217, a), 0);
    check_held(&e);

    set_destroyed(&mut e, false);
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert!(!jni::is_attached(&e));
    assert_eq!(word(&e, lock), 0);
    assert_eq!(word(&e, other), 0);
    assert_eq!(word(&e, main_lock), 1);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(call(&mut e, main_env, 218, main_handle), 0);
    assert_eq!(word(&e, main_lock), 0);
}

#[test]
fn monitor_table_counts_recursive_entries_across_objects() {
    let (mut e, env, lock) = fixture();
    let other = e.new_string("another monitor").unwrap();
    for _ in 0..4095 {
        assert_eq!(call(&mut e, env, 217, lock), 0);
    }
    assert_eq!(call(&mut e, env, 217, other), 0);
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, lock).unwrap();
    assert!(matches!(
        jni::guest_call(&mut e, 217),
        Err(crate::Error::GuestAbort(_))
    ));
    assert_eq!(word(&e, lock), 0x0ffe_0001);
    assert_eq!(call(&mut e, env, 218, other), 0);
    assert_eq!(call(&mut e, env, 217, lock), 0);
    assert_eq!(word(&e, lock), 0x0fff_0001);
    for _ in 0..4096 {
        assert_eq!(call(&mut e, env, 218, lock), 0);
    }
    assert_eq!(word(&e, lock), 0);
}

#[test]
fn contested_enter_preserves_owner_and_does_not_grant_the_lock() {
    let (mut e, env, lock) = fixture();
    let global = call(&mut e, env, 21, lock);
    assert_eq!(call(&mut e, env, 217, global), 0);
    let child = attach_child(&mut e, 0);
    e.set_ret(child).unwrap();
    e.uc.reg_write(RegisterARM64::X1, global).unwrap();
    assert!(matches!(
        jni::guest_call(&mut e, 217),
        Err(crate::Error::MonitorBlocked(object)) if object == lock
    ));
    let fat = 1 << 30;
    assert_eq!(word(&e, lock), fat);
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(word(&e, lock), fat);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(call(&mut e, env, 218, global), 0);
    assert_eq!(word(&e, lock), fat);
    assert_eq!(call(&mut e, env, 217, global), 0);
    assert_eq!(call(&mut e, env, 218, global), 0);
    assert_eq!(word(&e, lock), fat);
}

fn assert_illegal_exit(e: &mut Engine, env: u64, handle: u64, expected: &str) {
    assert_eq!(call(e, env, 218, handle) as i32, -1);
    let thrown = jni::pending(e).unwrap();
    let exception = &e.java_instances.values[&thrown];
    assert_eq!(exception.class, "java/lang/IllegalMonitorStateException");
    let key = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    );
    let Value::Reference(text) = exception.fields[&key] else {
        panic!("expected Throwable.detailMessage");
    };
    assert_eq!(
        String::from_utf16(&crate::strings::contents(e, text).unwrap()).unwrap(),
        expected
    );
    call(e, env, 17, 0);
    assert_eq!(jni::pending(e), None);
}

#[test]
fn unowned_exit_reports_object_or_class_mirror_and_allows_reuse() {
    let (mut e, env, lock) = fixture();
    let (peer, native) = jni::current_peer(&e).unwrap();
    let current = format!(r#"Thread[1,tid=1,Runnable,Thread*={native:#x},peer={peer:#x},"main"]"#);
    let mirror = e.intern_class("java/lang/String").unwrap();
    for (object, ty) in [
        (lock, "java.lang.Object"),
        (mirror, "java.lang.Class<java.lang.String>"),
    ] {
        let handle = call(&mut e, env, 25, object);
        let message =
            format!("unlock of unowned monitor on object of type '{ty}' on thread '{current}'");
        assert_illegal_exit(&mut e, env, handle, &message);
        assert_eq!(word(&e, lock), 0);
        assert_eq!(call(&mut e, env, 217, handle), 0);
        assert_eq!(call(&mut e, env, 218, handle), 0);
    }
}

#[test]
fn foreign_thin_exit_reports_both_threads_and_preserves_owner() {
    let (mut e, env, lock) = fixture();
    let (peer, native) = jni::current_peer(&e).unwrap();
    let owner = format!(r#"Thread[1,tid=1,Native,Thread*={native:#x},peer={peer:#x},"main"]"#);
    let global = call(&mut e, env, 21, lock);
    assert_eq!(call(&mut e, env, 217, global), 0);

    // ART's ShortDump includes the full name even when the kernel truncates it.
    let name = b"org.example.monitor-worker\0";
    let ptr = e.alloc_data(name.len() as u64, 8).unwrap();
    e.write(ptr, name).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, ptr).unwrap();
    e.write_u64(args + 16, 0).unwrap();
    let child = attach_child(&mut e, args);
    let (peer, native) = jni::current_peer(&e).unwrap();
    let current = format!(
        r#"Thread[2,tid=2,Runnable,Thread*={native:#x},peer={peer:#x},"org.example.monitor-worker"]"#
    );
    // ART monitor.cc passes a null Monitor* for a thin lock, despite the lock word owner.
    let message = format!(
        "unlock of monitor owned by '{owner}' on object of type 'java.lang.Object' \
         (where now the monitor appears unowned) on thread '{current}'"
    );
    assert_illegal_exit(&mut e, child, global, &message);
    assert_eq!(word(&e, lock), 1);
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(word(&e, lock), 1);
    assert_eq!(call(&mut e, env, 218, global), 0);
    assert_eq!(word(&e, lock), 0);
}

#[test]
fn detach_notifies_waiters_on_the_private_join_lock_after_native_peer_is_cleared() {
    use crate::scheduler::{ResumeGate, Wait};
    let (mut e, main_env, _) = fixture();
    attach_child(&mut e, 0);
    let (child, _) = jni::current_peer(&e).unwrap();
    let tid = e.current_tid;
    let lock_key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Value::Reference(lock) = e.java_instances.values[&child].fields[&lock_key] else {
        panic!("missing Thread.lock");
    };
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    let method = super::monitor_method_tests::lookup(&mut e, "wait", "(J)V");
    let handle = call(&mut e, main_env, 25, lock);
    for _ in 0..2 {
        assert_eq!(call(&mut e, main_env, 217, handle), 0);
    }
    e.set_ret(main_env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, handle).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    e.uc.reg_write(RegisterARM64::X3, 0).unwrap();
    assert!(
        matches!(jni::guest_call(&mut e, 61), Err(crate::Error::ObjectWaitBlocked(id)) if id == lock)
    );
    let gate = ResumeGate::default();
    gate.park(&mut e, Wait::Object(lock), 0x4000).unwrap();
    assert_eq!(e.current_tid, tid);
    assert!(e.scheduler.is_blocked(e.process_id));
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let key = ("java/lang/Thread".into(), "nativePeer".into(), "J".into());
    assert_eq!(e.java_instances.values[&child].fields[&key], Value::Long(0));
    assert!(!e.scheduler.is_blocked(e.process_id));
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    jni::guest_call(&mut e, 61).unwrap();
    for _ in 0..2 {
        assert_eq!(call(&mut e, main_env, 218, handle), 0);
    }
    assert_eq!(jni::pending(&e), None);
    e.cpu_clock.finish().unwrap();
}
