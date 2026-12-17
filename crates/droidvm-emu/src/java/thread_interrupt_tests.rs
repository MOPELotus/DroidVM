//! Android 16 libcore `Thread` interruption and ART `Monitor::Wait`.
use super::{monitor_method_tests, values::Value};
use crate::{jni, Engine, RegisterARM64};

fn call(e: &mut Engine, slot: u32, receiver: u64, id: u64, arg: u64) -> u64 {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
    jni::guest_call(e, slot).unwrap();
    e.reg(0).unwrap()
}

fn lookup(e: &mut Engine, class: u64, slot: u32, name: &str, signature: &str) -> u64 {
    let [method, descriptor] = [name, signature].map(|s| {
        let bytes = format!("{s}\0");
        let ptr = e.alloc_data(bytes.len() as u64, 8).unwrap();
        e.write(ptr, bytes.as_bytes()).unwrap();
        ptr
    });
    let id = call(e, slot, class, method, descriptor);
    assert_ne!(id, 0, "{name}{signature}");
    assert_eq!(call(e, slot, class, method, descriptor), id);
    assert_eq!(jni::pending(e), None);
    id
}

struct Thread {
    class: u64,
    handle: u64,
    interrupt: u64,
    query: u64,
    clear: u64,
}

fn fixture() -> (Engine, Thread) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let class = e.intern_class("java/lang/Thread").unwrap();
    let handle = call(&mut e, 25, main, 0, 0);
    assert_eq!(jni::resolve_reference(&e, handle).unwrap(), main);
    let thread = Thread {
        class,
        handle,
        interrupt: lookup(&mut e, class, 33, "interrupt", "()V"),
        query: lookup(&mut e, class, 33, "isInterrupted", "()Z"),
        clear: lookup(&mut e, class, 113, "interrupted", "()Z"),
    };
    (e, thread)
}

#[test]
fn instance_query_preserves_interrupt_and_static_query_consumes_it_once() {
    let (mut e, t) = fixture();
    for variant in 0..3 {
        let query = 37 + variant;
        let clear = 117 + variant;
        assert_eq!(call(&mut e, query, t.handle, t.query, 0), 0);
        // Repeated interrupts set one flag, not a counter.
        for _ in 0..2 {
            call(&mut e, 61 + variant, t.handle, t.interrupt, 0);
            assert_eq!(jni::pending(&e), None);
        }
        for _ in 0..2 {
            assert_eq!(call(&mut e, query, t.handle, t.query, 0), 1);
        }
        assert_eq!(call(&mut e, clear, t.class, t.clear, 0), 1);
        assert_eq!(call(&mut e, clear, t.class, t.clear, 0), 0);
        assert_eq!(call(&mut e, query, t.handle, t.query, 0), 0);
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn preinterrupted_wait_throws_clears_status_and_restores_recursive_ownership() {
    let (mut e, t) = fixture();
    let wait = monitor_method_tests::lookup(&mut e, "wait", "()V");
    assert_eq!(call(&mut e, 217, t.handle, 0, 0), 0);
    assert_eq!(call(&mut e, 217, t.handle, 0, 0), 0);
    call(&mut e, 61, t.handle, t.interrupt, 0);
    assert_eq!(call(&mut e, 37, t.handle, t.query, 0), 1);
    call(&mut e, 61, t.handle, wait, 0);
    let thrown = jni::pending(&e).unwrap();
    let exception = &e.java_instances.values[&thrown];
    assert_eq!(exception.class, "java/lang/InterruptedException");
    let key = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    );
    assert_eq!(exception.fields[&key], Value::Reference(0));
    call(&mut e, 17, 0, 0, 0);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(call(&mut e, 37, t.handle, t.query, 0), 0);
    assert_eq!(call(&mut e, 117, t.class, t.clear, 0), 0);
    assert_eq!(call(&mut e, 218, t.handle, 0, 0), 0);
    assert_eq!(call(&mut e, 218, t.handle, 0, 0), 0);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn interrupted_wait_defers_exception_until_relock_and_preserves_second_interrupt() {
    run_relock(false, false);
    run_relock(true, false);
    run_relock(true, true);
}

fn run_relock(notified: bool, timed: bool) {
    use crate::scheduler::{ResumeGate, Wait};
    use crate::Error;

    let (mut e, t) = fixture();
    let main = jni::resolve_reference(&e, t.handle).unwrap();
    let global = call(&mut e, 21, t.handle, 0, 0);
    let native = jni::current_peer(&e).unwrap().1;
    let id = jni::thin_lock_id(&e).unwrap();
    e.write(native, &[1, 2, 3]).unwrap();
    let wait = monitor_method_tests::lookup(&mut e, "wait", "(J)V");
    let notify = monitor_method_tests::lookup(&mut e, "notify", "()V");
    super::monitor_tests::attach_child(&mut e, 0);
    let child = e.current_tid;
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    for _ in 0..2 {
        assert_eq!(call(&mut e, 217, t.handle, 0, 0), 0);
    }

    let env = jni::install_env(&mut e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, t.handle).unwrap();
    e.uc.reg_write(RegisterARM64::X2, wait).unwrap();
    e.uc.reg_write(RegisterARM64::X3, if timed { 60_000 } else { 0 })
        .unwrap();
    assert!(matches!(
        jni::guest_call(&mut e, 61),
        Err(Error::ObjectWaitBlocked(object)) if object == main
    ));
    let gate = ResumeGate::default();
    gate.park(&mut e, Wait::Object(main), 0x4000).unwrap();
    assert_eq!(e.current_tid, child);
    let state = if timed { "TimedWaiting" } else { "Waiting" };
    assert_eq!(
        e.read(native, 4).unwrap(),
        [1, 2, 3, if timed { 68 } else { 71 }]
    );
    assert!(String::from_utf16(&jni::monitor_thread(&e, id).unwrap())
        .unwrap()
        .contains(&format!(",{state},")));
    assert_eq!(call(&mut e, 217, global, 0, 0), 0);
    if notified {
        call(&mut e, 61, global, notify, 0);
    }
    assert!(e.scheduler.is_blocked(e.process_id));
    call(&mut e, 61, global, t.interrupt, 0);
    assert_eq!(jni::pending(&e), None);
    assert!(!e.scheduler.is_blocked(e.process_id));

    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(jni::pending(&e), None);
    assert!(matches!(
        jni::guest_call(&mut e, 61),
        Err(Error::MonitorBlocked(object)) if object == main
    ));
    assert_eq!(jni::pending(&e), None);
    gate.park(&mut e, Wait::Monitor(main), 0x4000).unwrap();
    assert_eq!(e.current_tid, child);

    assert_eq!(e.read(native, 4).unwrap(), [1, 2, 3, 70]);
    assert!(String::from_utf16(&jni::monitor_thread(&e, id).unwrap())
        .unwrap()
        .contains(",Blocked,"));
    e.write(native, &[4, 5, 6]).unwrap();
    // The first interrupt has been consumed. Relocking itself is uninterruptible.
    assert_eq!(call(&mut e, 37, global, t.query, 0), 0);
    call(&mut e, 61, global, t.interrupt, 0);
    assert_eq!(call(&mut e, 37, global, t.query, 0), 1);
    assert_eq!(call(&mut e, 117, t.class, t.clear, 0), 0);
    assert!(e.scheduler.is_blocked(e.process_id));
    assert_eq!(call(&mut e, 218, global, 0, 0), 0);
    assert!(!e.scheduler.is_blocked(e.process_id));

    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(jni::pending(&e), None);
    jni::guest_call(&mut e, 61).unwrap();
    assert_eq!(e.read(native, 4).unwrap(), [4, 5, 6, 92]);
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&thrown].class,
        "java/lang/InterruptedException"
    );
    call(&mut e, 17, 0, 0, 0);
    assert_eq!(call(&mut e, 37, t.handle, t.query, 0), 1);
    assert_eq!(call(&mut e, 117, t.class, t.clear, 0), 1);
    assert_eq!(call(&mut e, 117, t.class, t.clear, 0), 0);
    for _ in 0..2 {
        assert_eq!(call(&mut e, 218, t.handle, 0, 0), 0);
    }
    assert_eq!(jni::pending(&e), None);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn invalid_wait_arguments_and_ownership_do_not_consume_interrupt() {
    let (mut e, t) = fixture();
    let wait = monitor_method_tests::lookup(&mut e, "wait", "(J)V");
    call(&mut e, 61, t.handle, t.interrupt, 0);
    for class in [
        "java/lang/IllegalMonitorStateException",
        "java/lang/IllegalArgumentException",
    ] {
        call(&mut e, 61, t.handle, wait, u64::MAX);
        assert_eq!(
            e.java_instances.values[&jni::pending(&e).unwrap()].class,
            class
        );
        call(&mut e, 17, 0, 0, 0);
        assert_eq!(call(&mut e, 37, t.handle, t.query, 0), 1);
        assert_eq!(call(&mut e, 217, t.handle, 0, 0), 0);
    }
    assert_eq!(call(&mut e, 117, t.class, t.clear, 0), 1);
    for _ in 0..2 {
        assert_eq!(call(&mut e, 218, t.handle, 0, 0), 0);
    }
}
