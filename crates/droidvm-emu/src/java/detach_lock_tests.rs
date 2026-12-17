//! ART `Thread::Destroy` clears nativePeer before notifying the private join monitor.
use super::{arrays, monitor_tests::attach_child, thread_group, values::Value};
use crate::{
    jni,
    scheduler::{ResumeGate, Wait},
    stdio::captured_stderr,
    Engine, Error, RegisterARM64,
};

fn reference(e: &Engine, object: u64, name: &str, descriptor: &str) -> u64 {
    let instance = &e.java_instances.values[&object];
    let key = (instance.class.clone(), name.into(), descriptor.into());
    let Value::Reference(id) = instance.fields[&key] else {
        panic!("expected reference for {name}");
    };
    assert_ne!(id, 0);
    id
}

fn call(e: &mut Engine, env: u64, slot: u32, object: u64) {
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::guest_call(e, slot).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
}

#[test]
fn detach_retries_only_the_private_lock_after_publishing_thread_death() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let members = reference(&e, group, "threads", "[Ljava/lang/Thread;");
    let child_env = attach_child(&mut e, 0);
    let tid = e.current_tid;
    let (peer, native) = jni::current_peer(&e).unwrap();
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;");
    let other = reference(&e, peer, "blockerLock", "Ljava/lang/Object;");
    assert_ne!(lock, other);
    assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), peer);
    call(&mut e, child_env, 217, other);
    call(&mut e, child_env, 217, other);
    let class = e.intern_class("java/lang/InterruptedException").unwrap();
    call(&mut e, child_env, 14, class);
    assert!(jni::pending(&e).is_some());
    assert!(captured_stderr(&e).is_empty());
    e.set_ret(e.jvm).unwrap();

    let gate = ResumeGate::default();
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    call(&mut e, env, 217, lock);
    gate.rotate(&mut e).unwrap();

    let check_death = |e: &Engine| {
        let count = (
            "java/lang/ThreadGroup".into(),
            "nthreads".into(),
            "I".into(),
        );
        let field = ("java/lang/Thread".into(), "nativePeer".into(), "J".into());
        assert_eq!(
            e.java_instances.values[&group].fields[&count],
            Value::Int(1)
        );
        assert_eq!(arrays::get_reference(e, members, 0).unwrap(), main);
        assert_eq!(arrays::get_reference(e, members, 1).unwrap(), 0);
        assert_eq!(
            e.java_instances.values[&peer].fields[&field],
            Value::Long(0)
        );
        assert_eq!(jni::pending(e), None);
        assert_eq!(
            captured_stderr(e),
            b"Exception in thread \"Thread-0\" java.lang.InterruptedException\n"
        );
    };

    for attempt in 0..2 {
        assert_eq!(e.current_tid, tid);
        assert_eq!(e.reg(0).unwrap(), e.jvm);
        assert!(matches!(jni::jvm_call(&mut e, 5), Err(Error::MonitorBlocked(id)) if id == lock));
        check_death(&e);
        assert_eq!(e.read_u64(tls).unwrap(), native);
        assert_eq!(e.read_u64(child_env + 8).unwrap(), native);

        gate.park(&mut e, Wait::Monitor(lock), 0x4000).unwrap();
        assert_eq!(e.current_tid, e.process_id);
        assert!(e.scheduler.is_blocked(tid));
        assert_eq!(e.read(native + 3, 1).unwrap(), [70]);
        assert_eq!(super::thread_current::native_peer(&e, peer).unwrap(), 0);
        assert!(!super::thread_current::status(&mut e, peer, true).unwrap());
        assert!(!super::thread_current::status(&mut e, peer, false).unwrap());
        assert!(e.scheduler.is_blocked(tid));
        if attempt == 0 {
            // Both child entries must already be gone. Main keeps this monitor
            // through the remaining retries to catch a repeated root cleanup.
            call(&mut e, env, 217, other);
        }
        call(&mut e, env, 218, lock);
        assert!(!e.scheduler.is_blocked(tid));
        if attempt == 0 {
            // Win the race before the woken child can retry DetachCurrentThread.
            call(&mut e, env, 217, lock);
        }
        gate.rotate(&mut e).unwrap();
    }
    assert_eq!(e.current_tid, tid);
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    check_death(&e);
    assert!(!jni::is_attached(&e));
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert!(e.read_u64(child_env).is_err());

    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    call(&mut e, env, 218, other);
    call(&mut e, env, 217, lock);
    call(&mut e, env, 218, lock);
    assert_eq!(jni::pending(&e), None);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn detach_waits_for_group_before_clearing_native_peer_and_notifying_joiners() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let members = reference(&e, group, "threads", "[Ljava/lang/Thread;");
    let child_env = attach_child(&mut e, 0);
    let tid = e.current_tid;
    let (peer, native) = jni::current_peer(&e).unwrap();
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;");
    let other = reference(&e, peer, "blockerLock", "Ljava/lang/Object;");
    call(&mut e, child_env, 217, other);
    call(&mut e, child_env, 217, other);
    let class = e.intern_class("java/lang/InterruptedException").unwrap();
    call(&mut e, child_env, 14, class);
    assert!(jni::pending(&e).is_some());
    assert!(captured_stderr(&e).is_empty());
    e.set_ret(e.jvm).unwrap();

    let gate = ResumeGate::default();
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    call(&mut e, env, 217, group);
    call(&mut e, env, 217, lock);
    gate.rotate(&mut e).unwrap();

    let check_phase = |e: &Engine, member: bool| {
        let count = (
            "java/lang/ThreadGroup".into(),
            "nthreads".into(),
            "I".into(),
        );
        let field = ("java/lang/Thread".into(), "nativePeer".into(), "J".into());
        assert_eq!(
            e.java_instances.values[&group].fields[&count],
            Value::Int(if member { 2 } else { 1 })
        );
        assert_eq!(arrays::get_reference(e, members, 0).unwrap(), main);
        assert_eq!(
            arrays::get_reference(e, members, 1).unwrap(),
            if member { peer } else { 0 }
        );
        assert_eq!(
            e.java_instances.values[&peer].fields[&field],
            Value::Long(if member { native as i64 } else { 0 })
        );
        assert_eq!(jni::pending(e), None);
        assert_eq!(
            captured_stderr(e),
            b"Exception in thread \"Thread-0\" java.lang.InterruptedException\n"
        );
    };

    for blocked in [group, lock] {
        assert_eq!(e.current_tid, tid);
        assert_eq!(e.reg(0).unwrap(), e.jvm);
        assert!(
            matches!(jni::jvm_call(&mut e, 5), Err(Error::MonitorBlocked(id)) if id == blocked)
        );
        check_phase(&e, blocked == group);
        assert_eq!(e.read_u64(tls).unwrap(), native);
        assert_eq!(e.read_u64(child_env + 8).unwrap(), native);

        gate.park(&mut e, Wait::Monitor(blocked), 0x4000).unwrap();
        assert_eq!(e.current_tid, e.process_id);
        assert!(e.scheduler.is_blocked(tid));
        assert_eq!(
            super::thread_current::status(&mut e, peer, true).unwrap(),
            blocked == group
        );
        assert!(e.scheduler.is_blocked(tid));
        if blocked == group {
            // Both JNI entries must already be released before ThreadGroup removal.
            call(&mut e, env, 217, other);
        }
        call(&mut e, env, 218, blocked);
        assert!(!e.scheduler.is_blocked(tid));
        gate.rotate(&mut e).unwrap();
    }

    assert_eq!(e.current_tid, tid);
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    check_phase(&e, false);
    assert!(!jni::is_attached(&e));
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert!(e.read_u64(child_env).is_err());
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    call(&mut e, env, 218, other);
    assert_eq!(jni::pending(&e), None);
    e.cpu_clock.finish().unwrap();
}
