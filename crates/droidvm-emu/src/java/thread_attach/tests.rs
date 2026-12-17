use super::{reference, thread_current, thread_group, thread_peer, Engine, Error, Value};
use crate::{
    java::{constructors::assign, thread_peer_tests::child},
    jni, RegisterARM64,
};

const NAME: &str = "org.example.worker";
const THREAD: &str = "java/lang/Thread";

fn ready() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let name = NAME.encode_utf16().collect::<Vec<_>>();
    // Use the grouped peer fixture, clearing its native address to model
    // Thread.start immediately before nativeCreate publishes the child.
    let peer = thread_peer::create(&mut e, 1, group, Some(&name), 3, true).unwrap();
    assign(&mut e, peer, THREAD, "nativePeer", "J", Value::Long(0)).unwrap();
    (e, peer)
}
fn tls(e: &Engine) -> u64 {
    e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56
}
fn call(e: &mut Engine, env: u64, slot: u32, arg: u64) -> u64 {
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, arg).unwrap();
    jni::guest_call(e, slot).unwrap();
    e.reg(0).unwrap()
}
#[test]
fn child_owns_environment_and_reuses_existing_peer() {
    let (mut e, peer) = ready();
    let main = jni::current_peer(&e).unwrap();
    let main_env = jni::install_env(&mut e).unwrap().0;
    let main_id = jni::thin_lock_id(&e).unwrap();
    child(&mut e);
    e.java_methods.set_test_execution_depth(2);
    jni::bind_java_thread(&mut e, peer, true).unwrap();
    assert!(jni::unbind_java_thread(&mut e).is_err());
    e.java_methods.set_test_execution_depth(0);
    let env = jni::install_env(&mut e).unwrap().0;
    let (id, native) = jni::current_peer(&e).unwrap();
    assert_eq!(id, peer);
    assert_eq!(thread_current::current(&e).unwrap(), peer);
    assert_ne!(env, main_env);
    assert_ne!(native, main.1);
    assert_ne!(jni::thin_lock_id(&e).unwrap(), main_id);
    assert_eq!(e.read_u64(env + 8).unwrap(), native);
    assert_eq!(e.read_u64(tls(&e)).unwrap(), native);
    assert_eq!(e.read(native + 16, 4).unwrap(), 1_u32.to_le_bytes());
    assert_eq!(crate::pthread::nice(&e, e.current_tid), Some(13));
    assert_eq!(
        e.thread_names.bytes(e.current_tid).unwrap(),
        &NAME.as_bytes()[NAME.len() - 15..]
    );
    let local = call(&mut e, env, 25, peer);
    assert_eq!(jni::resolve_reference(&e, local).unwrap(), peer);
    e.set_ret(e.jvm).unwrap();
    assert!(matches!(
        jni::jvm_call(&mut e, 5),
        Err(Error::GuestAbort(_))
    ));
    jni::unbind_java_thread(&mut e).unwrap();
    assert_eq!(thread_current::native_peer(&e, peer).unwrap(), 0);
    assert_eq!(e.read_u64(tls(&e)).unwrap(), 0);
    assert!(e.read_u64(env).is_err());
    assert!(jni::resolve_reference(&e, local).is_err());
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(jni::current_peer(&e).unwrap(), main);
    assert_eq!(jni::thin_lock_id(&e).unwrap(), main_id);
}

#[test]
fn rejected_bind_rolls_back_child_tls_and_never_restarts_terminated_peer() {
    let (mut e, peer) = ready();
    assert!(jni::bind_java_thread(&mut e, peer, true).is_err());
    assert!(jni::unbind_java_thread(&mut e).is_err());
    child(&mut e);
    assert!(jni::bind_java_thread(&mut e, peer, false).is_err());
    assign(&mut e, peer, THREAD, "priority", "I", Value::Int(11)).unwrap();
    assert!(jni::bind_java_thread(&mut e, peer, true).is_err());
    assert!(!jni::is_attached(&e));
    assert_eq!(e.read_u64(tls(&e)).unwrap(), 0);
    assert_eq!(thread_current::native_peer(&e, peer).unwrap(), 0);
    assign(&mut e, peer, THREAD, "priority", "I", Value::Int(5)).unwrap();
    jni::bind_java_thread(&mut e, peer, true).unwrap();
    assert!(jni::bind_java_thread(&mut e, peer, true).is_err());
    jni::unbind_java_thread(&mut e).unwrap();
    assert!(jni::bind_java_thread(&mut e, peer, true).is_err());
    assert!(!jni::is_attached(&e));
}

#[test]
fn uncaught_exception_uses_full_java_name_and_clears_pending() {
    let (mut e, peer) = ready();
    child(&mut e);
    jni::bind_java_thread(&mut e, peer, true).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let class = e.intern_class("java/lang/InterruptedException").unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    assert_eq!(call(&mut e, env, 14, class), 0);
    assert!(jni::pending(&e).is_some());
    jni::unbind_java_thread(&mut e).unwrap();
    assert_eq!(
        crate::stdio::captured_stderr(&e),
        format!("Exception in thread \"{NAME}\" java.lang.InterruptedException\n").as_bytes()
    );
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn join_monitor_contention_keeps_environment_for_retry() {
    let (mut e, peer) = ready();
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;").unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    assert_eq!(call(&mut e, env, 217, lock), 0);
    child(&mut e);
    jni::bind_java_thread(&mut e, peer, true).unwrap();
    assert!(matches!(jni::unbind_java_thread(&mut e),Err(Error::MonitorBlocked(id)) if id==lock));
    assert!(jni::is_attached(&e));
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(call(&mut e, env, 218, lock), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    jni::unbind_java_thread(&mut e).unwrap();
    assert!(!jni::is_attached(&e));
}

#[test]
fn managed_threads_restore_parent_registers_and_reap_their_mappings() {
    let (mut e, peer) = ready();
    let main = jni::current_peer(&e).unwrap();
    let tid = e.current_tid;
    let tls = tls(&e);
    e.set_ret(0x1234).unwrap();
    e.java_methods.set_test_execution_depth(2);
    crate::pthread::managed::create(&mut e, peer, 0, true).unwrap();
    assert_eq!(e.current_tid, tid);
    assert_eq!(e.reg(0).unwrap(), 0x1234);
    assert_eq!(e.pending_java_threads(), 1);
    assert_eq!(e.pthreads.live_count(), 2);
    assert_ne!(thread_current::native_peer(&e, peer).unwrap(), 0);
    assert!(e.run_pending_java_threads(1).is_err());
    e.java_methods.set_test_execution_depth(0);
    assert_eq!(e.run_pending_java_threads(0).unwrap(), 0);
    assert_eq!(e.run_pending_java_threads(2).unwrap(), 1);
    assert_eq!(e.pending_java_threads(), 0);
    assert_eq!(e.pthreads.live_count(), 1);
    assert_eq!(thread_current::native_peer(&e, peer).unwrap(), 0);
    assert_eq!(jni::current_peer(&e).unwrap(), main);
    assert_eq!(e.reg(0).unwrap(), 0x1234);
    assert_eq!(e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56, tls);
}

#[test]
fn managed_threads_reject_bad_peers_without_leaking_a_slot() {
    let (mut e, peer) = ready();
    let main = jni::current_peer(&e).unwrap();
    for _ in 0..35 {
        assert!(crate::pthread::managed::create(&mut e, peer, 0, false).is_err());
        assert_eq!(e.pthreads.live_count(), 1);
    }
    assert_eq!(jni::current_peer(&e).unwrap(), main);
    assert_eq!(e.pending_java_threads(), 0);
    crate::pthread::managed::create(&mut e, peer, 0, true).unwrap();
    assert_eq!(e.run_pending_java_threads(1).unwrap(), 1);
}

#[test]
fn managed_detach_resumes_after_join_lock_contention() {
    let (mut e, peer) = ready();
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;").unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    assert_eq!(call(&mut e, env, 217, lock), 0);
    crate::pthread::managed::create(&mut e, peer, 0, true).unwrap();
    assert!(matches!(e.run_pending_java_threads(1), Err(Error::MonitorBlocked(id)) if id == lock));
    assert_eq!(e.pending_java_threads(), 1);
    assert_eq!(call(&mut e, env, 218, lock), 0);
    assert_eq!(e.run_pending_java_threads(1).unwrap(), 1);
    assert_eq!(e.pthreads.live_count(), 1);
}

#[test]
fn managed_detach_preserves_run_failure_across_a_blocked_join() {
    let (mut e, peer) = ready();
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;").unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    assert_eq!(call(&mut e, env, 217, lock), 0);
    crate::pthread::managed::create(&mut e, peer, 0, true).unwrap();
    let key = (
        THREAD.into(),
        "target".into(),
        "Ljava/lang/Runnable;".into(),
    );
    e.java_instances
        .values
        .get_mut(&peer)
        .unwrap()
        .fields
        .remove(&key);
    assert!(matches!(e.run_pending_java_threads(1), Err(Error::MonitorBlocked(id)) if id == lock));
    assert_eq!(call(&mut e, env, 218, lock), 0);
    e.java_instances
        .values
        .get_mut(&peer)
        .unwrap()
        .fields
        .insert(key, Value::Reference(0));
    assert!(matches!(
        e.run_pending_java_threads(1),
        Err(Error::InvalidJavaObject(_))
    ));
    assert_eq!(e.pending_java_threads(), 0);
    assert_eq!(e.pthreads.live_count(), 1);
}
