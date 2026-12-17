//! Android 16 `Thread.java` lines 1365, 1623–1649 and 1716: join waits on Thread.lock.
use super::{monitor_method_tests, monitor_tests::attach_child, values::Value};
use crate::{
    jni,
    scheduler::{ResumeGate, Wait},
    Engine, Error, RegisterARM64,
};

fn args(e: &mut Engine, receiver: u64, method: u64, arg: u64) {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
}

fn call(e: &mut Engine, slot: u32, receiver: u64, method: u64) -> u64 {
    args(e, receiver, method, 0);
    jni::guest_call(e, slot).unwrap();
    e.reg(0).unwrap()
}

fn method(e: &mut Engine, name: &str, signature: &str) -> u64 {
    let class = e.intern_class("java/lang/Thread").unwrap();
    let [name, descriptor] = [name, signature].map(|s| {
        let text = format!("{s}\0");
        let address = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(address, text.as_bytes()).unwrap();
        address
    });
    args(e, class, name, descriptor);
    jni::guest_call(e, 33).unwrap();
    assert_eq!(jni::pending(e), None);
    let id = e.reg(0).unwrap();
    assert_ne!(id, 0);
    id
}

struct Fixture {
    gate: ResumeGate,
    main: u64,
    target: u64,
    lock: u64,
    tid: u32,
    join: u64,
    alive: u64,
    interrupt: u64,
    interrupted: u64,
}

impl Fixture {
    fn park(&self, e: &mut Engine) {
        assert_eq!(e.current_tid, e.process_id);
        assert!(matches!(
            jni::guest_call(e, 61),
            Err(Error::ObjectWaitBlocked(id)) if id == self.lock
        ));
        assert_eq!(jni::pending(e), None);
        self.gate.park(e, Wait::Object(self.lock), 0x4000).unwrap();
        assert_eq!(e.current_tid, self.tid);
        assert!(e.scheduler.is_blocked(e.process_id));
    }

    fn resume(&self, e: &mut Engine) {
        assert!(!e.scheduler.is_blocked(e.process_id));
        self.gate.rotate(e).unwrap();
        assert_eq!(e.current_tid, e.process_id);
    }

    fn detach_and_finish(&self, e: &mut Engine) {
        e.set_ret(e.jvm).unwrap();
        jni::jvm_call(e, 5).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        self.resume(e);
        jni::guest_call(e, 61).unwrap();
        assert_eq!(jni::pending(e), None);
        assert_eq!(call(e, 37, self.target, self.alive), 0);
    }
}

fn parked_join() -> (Engine, Fixture) {
    park_for(0)
}

fn park_for(ms: u64) -> (Engine, Fixture) {
    let mut e = Engine::new().unwrap();
    e.configure_clock(
        std::time::Duration::from_secs(10),
        std::time::Duration::ZERO,
    )
    .unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let main = call(&mut e, 21, main, 0);
    attach_child(&mut e, 0);
    let tid = e.current_tid;
    let (peer, _) = jni::current_peer(&e).unwrap();
    let target = call(&mut e, 21, peer, 0);
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Value::Reference(lock) = e.java_instances.values[&peer].fields[&key] else {
        panic!("missing private Thread.lock");
    };
    assert_ne!(lock, peer);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    let test = Fixture {
        gate: ResumeGate::default(),
        main,
        target,
        lock,
        tid,
        join: method(&mut e, "join", "()V"),
        alive: method(&mut e, "isAlive", "()Z"),
        interrupt: method(&mut e, "interrupt", "()V"),
        interrupted: method(&mut e, "isInterrupted", "()Z"),
    };
    assert_eq!(call(&mut e, 37, target, test.alive), 1);
    let entry = if ms == 0 {
        test.join
    } else {
        method(&mut e, "join", "(J)V")
    };
    args(&mut e, target, entry, ms);
    test.park(&mut e);
    (e, test)
}

#[test]
fn join_rechecks_liveness_after_early_notify_and_dead_join_preserves_interrupt() {
    let (mut e, test) = parked_join();
    let notify = monitor_method_tests::lookup(&mut e, "notify", "()V");
    let lock = call(&mut e, 25, test.lock, 0);
    assert_eq!(call(&mut e, 217, lock, 0), 0);
    call(&mut e, 61, lock, notify);
    assert_eq!(jni::pending(&e), None);
    assert!(e.scheduler.is_blocked(e.process_id));
    assert_eq!(call(&mut e, 218, lock, 0), 0);
    test.resume(&mut e);
    // Replay the suspended call with its original registers. The target is still alive.
    test.park(&mut e);
    test.detach_and_finish(&mut e);

    call(&mut e, 61, test.main, test.interrupt);
    assert_eq!(call(&mut e, 37, test.main, test.interrupted), 1);
    call(&mut e, 61, test.target, test.join);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(call(&mut e, 37, test.main, test.interrupted), 1);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn interrupting_join_clears_the_waiters_flag_and_allows_another_join() {
    let (mut e, test) = parked_join();
    call(&mut e, 61, test.main, test.interrupt);
    assert_eq!(jni::pending(&e), None);
    test.resume(&mut e);
    jni::guest_call(&mut e, 61).unwrap();
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&thrown].class,
        "java/lang/InterruptedException"
    );
    call(&mut e, 17, 0, 0);
    assert_eq!(call(&mut e, 37, test.main, test.interrupted), 0);
    assert_eq!(call(&mut e, 37, test.target, test.alive), 1);
    args(&mut e, test.target, test.join, 0);
    test.park(&mut e);
    test.detach_and_finish(&mut e);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn join_entry_survives_deleted_global_target_and_rechecks_after_lock_contention() {
    let (mut e, test) = parked_join();
    call(&mut e, 61, test.main, test.interrupt);
    let lock = call(&mut e, 25, test.lock, 0);
    assert_eq!(call(&mut e, 217, lock, 0), 0);
    test.resume(&mut e);
    assert!(matches!(jni::guest_call(&mut e,61),Err(Error::MonitorBlocked(o)) if o==test.lock));
    test.gate
        .park(&mut e, Wait::Monitor(test.lock), 0x4000)
        .unwrap();
    assert_eq!(call(&mut e, 218, lock, 0), 0);
    test.resume(&mut e);
    jni::guest_call(&mut e, 61).unwrap();
    assert!(jni::pending(&e).is_some());
    call(&mut e, 17, 0, 0);
    let temporary = call(&mut e, 21, test.target, 0);
    test.gate.rotate(&mut e).unwrap();
    assert_eq!(call(&mut e, 217, lock, 0), 0);
    test.gate.rotate(&mut e).unwrap();
    args(&mut e, temporary, test.join, 0);
    assert!(matches!(jni::guest_call(&mut e,61),Err(Error::MonitorBlocked(o)) if o==test.lock));
    test.gate
        .park(&mut e, Wait::Monitor(test.lock), 0x4000)
        .unwrap();
    call(&mut e, 22, temporary, 0);
    assert_eq!(call(&mut e, 218, lock, 0), 0);
    test.resume(&mut e);
    test.park(&mut e);
    test.detach_and_finish(&mut e);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn unschedulable_self_join_unwinds_only_its_own_monitor_depth() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(
        std::time::Duration::from_secs(10),
        std::time::Duration::ZERO,
    )
    .unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let join = method(&mut e, "join", "()V");
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Value::Reference(lock) = e.java_instances.values[&main].fields[&key] else {
        panic!()
    };
    assert_eq!(call(&mut e, 217, lock, 0), 0);
    for _ in 0..2 {
        args(&mut e, main, join, 0);
        assert!(matches!(jni::guest_call(&mut e,61),Err(Error::ObjectWaitBlocked(o)) if o==lock));
        assert!(
            matches!(super::monitor::object::park(&mut e,&ResumeGate::default(),lock,0x4000),Err(Error::ObjectWaitBlocked(o)) if o==lock)
        );
    }
    assert_eq!(call(&mut e, 218, lock, 0), 0);
    assert_eq!(call(&mut e, 218, lock, 0), u64::from(u32::MAX));
    assert_eq!(
        e.java_instances.values[&jni::pending(&e).unwrap()].class,
        "java/lang/IllegalMonitorStateException"
    );
}

#[test]
fn timed_join_compares_guest_wall_to_the_original_base_after_early_wakes() {
    use std::time::Duration;
    let (mut e, test) = park_for(60_000);
    let notify = monitor_method_tests::lookup(&mut e, "notify", "()V");
    let lock = call(&mut e, 25, test.lock, 0);
    for wall in [10, 5, 69, 70] {
        e.configure_clock(Duration::from_secs(wall), Duration::ZERO)
            .unwrap();
        assert_eq!(call(&mut e, 217, lock, 0), 0);
        call(&mut e, 61, lock, notify);
        assert_eq!(call(&mut e, 218, lock, 0), 0);
        test.resume(&mut e);
        if wall < 70 {
            test.park(&mut e);
        }
    }
    jni::guest_call(&mut e, 61).unwrap();
    assert_eq!(jni::pending(&e), None);
    assert!(!e.scheduler.has_timers());
    assert_eq!(call(&mut e, 37, test.target, test.alive), 1);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn wait_timeout_survives_contended_lock_reacquisition() {
    let (mut e, test) = park_for(60_000);
    let lock = call(&mut e, 25, test.lock, 0);
    assert_eq!(call(&mut e, 217, lock, 0), 0);
    e.scheduler.arm(e.process_id, 0);
    e.scheduler.poll_timers().unwrap();
    test.resume(&mut e);
    assert!(matches!(jni::guest_call(&mut e,61),Err(Error::MonitorBlocked(o)) if o==test.lock));
    test.gate
        .park(&mut e, Wait::Monitor(test.lock), 0x4000)
        .unwrap();
    assert_eq!(call(&mut e, 218, lock, 0), 0);
    test.resume(&mut e);
    assert!(
        matches!(jni::guest_call(&mut e, 61),Err(Error::Clock(msg)) if msg.contains("Thread.join"))
    );
    assert_eq!(jni::pending(&e), None);
    assert!(!e.scheduler.has_timers());
    e.cpu_clock.finish().unwrap();
}
