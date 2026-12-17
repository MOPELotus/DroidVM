//! Android 16 `Thread.java` lines 196, 240 and 790–808: synchronized ID allocation.
use super::{arrays, thread_group, thread_peer_tests::child, values::Value};
use crate::{
    jni,
    scheduler::{ResumeGate, Wait},
    strings, Engine, Error, RegisterARM64,
};

const THREAD: &str = "java/lang/Thread";
const NAME: &str = "named-daemon";

fn field(e: &Engine, object: u64, name: &str, ty: &str) -> Value {
    let instance = &e.java_instances.values[&object];
    instance.fields[&(instance.class.clone(), name.into(), ty.into())].clone()
}

fn check_group(e: &Engine, group: u64, main: u64, peer: u64, unstarted: i32) {
    let Value::Reference(members) = field(e, group, "threads", "[Ljava/lang/Thread;") else {
        panic!("missing group members");
    };
    assert_eq!(
        field(e, group, "nUnstartedThreads", "I"),
        Value::Int(unstarted)
    );
    assert_eq!(
        field(e, group, "nthreads", "I"),
        Value::Int(if peer == 0 { 1 } else { 2 })
    );
    for (index, expected) in [main, peer, 0, 0].into_iter().enumerate() {
        assert_eq!(
            arrays::get_reference(e, members, index as i32).unwrap(),
            expected
        );
    }
}

fn counters(e: &Engine, anonymous: i32, sequence: i64) {
    let fields = &e.java_methods.classes[THREAD].fields;
    assert_eq!(
        fields[&("threadInitNumber".into(), "I".into())],
        Value::Int(anonymous)
    );
    assert_eq!(
        fields[&("threadSeqNumber".into(), "J".into())],
        Value::Long(sequence)
    );
}

fn named_args(e: &mut Engine) -> u64 {
    let args = e.alloc_data(24, 8).unwrap();
    let name = e.alloc_data(NAME.len() as u64 + 1, 8).unwrap();
    e.write(name, format!("{NAME}\0").as_bytes()).unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, name).unwrap();
    e.write_u64(args + 16, 0).unwrap();
    args
}

fn monitor(e: &mut Engine, env: u64, slot: u32, object: u64) {
    assert_eq!(e.current_tid, e.process_id);
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::guest_call(e, slot).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
}

fn run_attach(daemon: bool, cancel_at: Option<usize>) {
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let class = e.intern_class(THREAD).unwrap();
    let out = e.alloc_data(crate::PAGE, crate::PAGE).unwrap();
    e.write(out, &[0xa5; 8]).unwrap();
    let (slot, args) = if daemon {
        (7, named_args(&mut e))
    } else {
        (4, 0)
    };
    let anonymous = i32::from(!daemon);
    monitor(&mut e, env, 217, class);
    child(&mut e);
    let before = e.java_instances.values.len();
    let gate = ResumeGate::default();
    let tid = e.current_tid;
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, args).unwrap();
    let mut native = 0;
    for (step, lock) in [class, group].into_iter().enumerate() {
        assert_eq!(e.current_tid, tid);
        assert!(
            matches!(jni::jvm_call(&mut e, slot), Err(Error::MonitorBlocked(id)) if id == lock)
        );
        assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
        assert!(jni::current_peer(&e).is_err());
        assert_eq!(jni::pending(&e), None);
        check_group(&e, group, main, 0, 1);
        if lock == class {
            // addUnstarted precedes both nextThreadNum and nextThreadID.
            counters(&e, 0, 1);
            native = e.read_u64(tls).unwrap();
            assert_ne!(native, 0);
        } else {
            // The constructor has completed, but ThreadGroup.add still waits.
            counters(&e, anonymous, 2);
            assert_eq!(e.read_u64(tls).unwrap(), native);
        }
        gate.park(&mut e, Wait::Monitor(lock), 0x4000).unwrap();
        assert!(e.scheduler.is_blocked(tid));
        if lock == class && cancel_at != Some(step) {
            monitor(&mut e, env, 217, group);
        }
        monitor(&mut e, env, 218, lock);
        assert!(!e.scheduler.is_blocked(tid));
        if cancel_at == Some(step) {
            e.uc.mem_protect(out, crate::PAGE, Prot::READ).unwrap();
        }
        gate.rotate(&mut e).unwrap();
        if cancel_at == Some(step) {
            assert!(matches!(
                jni::jvm_call(&mut e, slot),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
            assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
            assert_eq!(e.read_u64(tls).unwrap(), 0);
            assert!(e.read(native, 1).is_err());
            assert_eq!(e.java_instances.values.len(), before);
            assert!(!jni::is_attached(&e));
            check_group(&e, group, main, 0, 0);
            // A completed ID assignment may have been observed before this
            // last retry. Never roll the sequence back across suspension.
            if step == 0 {
                counters(&e, 0, 1);
            } else {
                counters(&e, anonymous, 2);
            }
            e.cpu_clock.finish().unwrap();
            return;
        }
    }
    assert_eq!(e.current_tid, tid);
    jni::jvm_call(&mut e, slot).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(jni::pending(&e), None);
    let (peer, thread) = jni::current_peer(&e).unwrap();
    assert_eq!(thread, native);
    assert_eq!(e.read_u64(e.read_u64(out).unwrap() + 8).unwrap(), native);
    check_group(&e, group, main, peer, 0);
    counters(&e, anonymous, 2);
    assert_eq!(field(&e, peer, "tid", "J"), Value::Long(2));
    assert_eq!(field(&e, peer, "daemon", "Z"), Value::Boolean(daemon));
    let Value::Reference(name) = field(&e, peer, "name", "Ljava/lang/String;") else {
        panic!("missing thread name");
    };
    assert_eq!(
        String::from_utf16(&strings::contents(&e, name).unwrap()).unwrap(),
        if daemon { NAME } else { "Thread-0" }
    );
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    check_group(&e, group, main, 0, 0);
    counters(&e, anonymous, 2);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn anonymous_attach_waits_for_class_before_generating_name_and_id() {
    run_attach(false, None);
}

#[test]
fn named_daemon_waits_for_class_only_for_id_and_keeps_explicit_name() {
    run_attach(true, None);
}

#[test]
fn cancellation_releases_reservation_and_retains_only_published_counter_updates() {
    for daemon in [false, true] {
        for step in [0, 1] {
            run_attach(daemon, Some(step));
        }
    }
}
