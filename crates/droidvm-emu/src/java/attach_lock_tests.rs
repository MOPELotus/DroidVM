//! ART daemon attachment blocked on the bootstrap main group's monitor.
use super::{arrays, thread_group, thread_peer_tests::child, values::Value};
use crate::{
    jni,
    scheduler::{ResumeGate, Wait},
    strings, Engine, Error, RegisterARM64,
};

const NAME: &str = "org.example.附加-worker";

fn call(e: &mut Engine, env: u64, slot: u32, object: u64) -> u64 {
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::guest_call(e, slot).unwrap();
    e.reg(0).unwrap()
}

fn field(e: &Engine, object: u64, name: &str, ty: &str) -> Value {
    let instance = &e.java_instances.values[&object];
    instance.fields[&(instance.class.clone(), name.into(), ty.into())].clone()
}

fn check_group(e: &Engine, group: u64, main: u64, attached: u64) {
    let Value::Reference(members) = field(e, group, "threads", "[Ljava/lang/Thread;") else {
        panic!("missing group members");
    };
    let count = if attached == 0 { 1 } else { 2 };
    assert_eq!(field(e, group, "nthreads", "I"), Value::Int(count));
    assert_eq!(field(e, group, "nUnstartedThreads", "I"), Value::Int(0));
    for (index, expected) in [main, attached, 0, 0].into_iter().enumerate() {
        assert_eq!(
            arrays::get_reference(e, members, index as i32).unwrap(),
            expected
        );
    }
}

#[test]
fn daemon_attach_reuses_decoded_arguments_and_native_identity_across_two_wakes() {
    run_attach(false);
}

#[test]
fn group_destroyed_during_attach_rejects_and_unregisters_the_native_thread() {
    run_attach(true);
}

fn check_daemon(e: &Engine, peer: u64, group: u64) {
    assert_eq!(field(e, peer, "daemon", "Z"), Value::Boolean(true));
    assert_eq!(field(e, peer, "tid", "J"), Value::Long(2));
    assert_eq!(
        field(e, peer, "group", "Ljava/lang/ThreadGroup;"),
        Value::Reference(group)
    );
    let Value::Reference(text) = field(e, peer, "name", "Ljava/lang/String;") else {
        panic!("missing Java thread name");
    };
    assert_eq!(
        String::from_utf16(&strings::contents(e, text).unwrap()).unwrap(),
        NAME
    );
}

fn destroy_group(e: &mut Engine, group: u64) {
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
        .unwrap() = Value::Boolean(true);
}

fn run_attach(destroy: bool) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let global = call(&mut e, env, 21, group);
    assert_eq!(jni::resolve_reference(&e, global).unwrap(), group);
    let out = e.alloc_data(16, 8).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    let name = e.alloc_data(NAME.len() as u64 + 1, 8).unwrap();
    e.write(out, &[0xa5; 16]).unwrap();
    e.write(name, format!("{NAME}\0").as_bytes()).unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, name).unwrap();
    e.write_u64(args + 16, global).unwrap();
    assert_eq!(call(&mut e, env, 217, group), 0);
    child(&mut e);
    let tid = e.current_tid;
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, args).unwrap();

    let gate = ResumeGate::default();
    let mut native = 0;
    for attempt in 0..2 {
        assert_eq!(e.current_tid, tid);
        assert_eq!(e.reg(0).unwrap(), e.jvm);
        assert!(matches!(jni::jvm_call(&mut e, 7), Err(Error::MonitorBlocked(id)) if id == group));
        if attempt == 0 {
            native = e.read_u64(tls).unwrap();
            assert_ne!(native, 0);
        }
        assert_eq!(e.read_u64(tls).unwrap(), native);
        assert_eq!(e.read(native + 12, 4).unwrap(), tid.to_le_bytes());
        assert_eq!(e.read(native + 16, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(e.read(out, 16).unwrap(), [0xa5; 16]);
        assert!(jni::current_peer(&e).is_err());
        assert_eq!(jni::pending(&e), None);
        check_group(&e, group, main, 0);

        gate.park(&mut e, Wait::Monitor(group), 0x4000).unwrap();
        assert_eq!(e.current_tid, e.process_id);
        assert!(e.scheduler.is_blocked(tid));
        if attempt == 0 {
            // The suspended call must not dereference either argument again.
            e.write(name, b"changed\0").unwrap();
            call(&mut e, env, 22, global);
            assert!(jni::resolve_reference(&e, global).is_err());
        } else if destroy {
            destroy_group(&mut e, group);
        }
        assert_eq!(call(&mut e, env, 218, group), 0);
        assert!(!e.scheduler.is_blocked(tid));
        if attempt == 0 {
            assert_eq!(call(&mut e, env, 217, group), 0);
        }
        gate.rotate(&mut e).unwrap();
    }

    assert_eq!(e.current_tid, tid);
    jni::jvm_call(&mut e, 7).unwrap();
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.read(out + 8, 8).unwrap(), [0xa5; 8]);
    if destroy {
        assert_eq!(e.reg(0).unwrap() as i32, -1);
        assert_eq!(e.read_u64(out).unwrap(), 0);
        assert!(!jni::is_attached(&e));
        assert!(e.read_u64(native).is_err());
    } else {
        assert_eq!(e.reg(0).unwrap(), 0);
        let (peer, thread) = jni::current_peer(&e).unwrap();
        assert_eq!(thread, native);
        assert_eq!(e.read_u64(tls).unwrap(), native);
        assert_eq!(e.read_u64(e.read_u64(out).unwrap() + 8).unwrap(), native);
        check_daemon(&e, peer, group);
        check_group(&e, group, main, peer);
        e.set_ret(e.jvm).unwrap();
        jni::jvm_call(&mut e, 5).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
    }
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert_eq!(jni::main_peer(&e), Some(main));
    check_group(&e, group, main, 0);
    e.cpu_clock.finish().unwrap();
}

#[test]
fn failed_resumed_attach_drops_only_its_own_unpublished_objects() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    let name = e.alloc_data(8, 8).unwrap();
    e.write(name, b"worker\0").unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, name).unwrap();
    e.write_u64(args + 16, 0).unwrap();
    e.write(out, &[0xaa; 8]).unwrap();
    assert_eq!(call(&mut e, env, 217, group), 0);
    child(&mut e);
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let count = e.java_instances.values.len();
    let unpublished_name = e.objects.next;
    let attach = |e: &mut Engine| {
        e.set_ret(e.jvm).unwrap();
        e.uc.reg_write(RegisterARM64::X1, out).unwrap();
        e.uc.reg_write(RegisterARM64::X2, args).unwrap();
        jni::jvm_call(e, 4)
    };
    assert!(matches!(attach(&mut e),Err(Error::MonitorBlocked(g)) if g==group));
    let native = e.read_u64(tls).unwrap();
    assert_ne!(native, 0);
    assert_eq!(e.java_instances.values.len(), count + 3);
    assert!(strings::is_string(&e, unpublished_name));
    let gate = ResumeGate::default();
    gate.park(&mut e, Wait::Monitor(group), 0x4000).unwrap();
    let other = e.new_string("other thread").unwrap();
    let cursor = e.objects.next;
    assert_eq!(call(&mut e, env, 218, group), 0);
    gate.rotate(&mut e).unwrap();
    e.objects.next = crate::DATA_ARENA + crate::ARENA_LIMIT;
    assert!(matches!(
        jni::jvm_call(&mut e, 4),
        Err(Error::Allocation(_))
    ));
    assert_eq!(e.objects.next, crate::DATA_ARENA + crate::ARENA_LIMIT);
    e.objects.next = cursor;
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert_eq!(e.read(out, 8).unwrap(), [0xaa; 8]);
    assert!(e.read(native, 1).is_err());
    assert_eq!(e.java_instances.values.len(), count);
    assert!(!strings::is_string(&e, unpublished_name));
    assert_eq!(
        String::from_utf16(&strings::contents(&e, other).unwrap()).unwrap(),
        "other thread"
    );
    check_group(&e, group, main, 0);
    attach(&mut e).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let (peer, next) = jni::current_peer(&e).unwrap();
    assert_ne!(next, native);
    check_group(&e, group, main, peer);
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    e.cpu_clock.finish().unwrap();
}

#[test]
fn protected_output_after_wake_cancels_attachment_and_consumes_retry() {
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let out = e.alloc_data(crate::PAGE, crate::PAGE).unwrap();
    e.write(out, &[0xa5; 8]).unwrap();
    assert_eq!(call(&mut e, env, 217, group), 0);
    child(&mut e);
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let before = e.java_instances.values.len();
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    assert!(matches!(jni::jvm_call(&mut e,4),Err(Error::MonitorBlocked(id)) if id==group));
    let native = e.read_u64(tls).unwrap();
    let gate = ResumeGate::default();
    gate.park(&mut e, Wait::Monitor(group), 0x4000).unwrap();
    e.uc.mem_protect(out, crate::PAGE, Prot::READ).unwrap();
    assert_eq!(call(&mut e, env, 218, group), 0);
    gate.rotate(&mut e).unwrap();
    assert!(matches!(
        jni::jvm_call(&mut e, 4),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
    assert_eq!(e.scheduler.monitor_retry(), None);
    assert!(!jni::is_attached(&e));
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert!(e.read(native, 1).is_err());
    assert_eq!(e.java_instances.values.len(), before);
    check_group(&e, group, main, 0);
    e.uc.mem_protect(out, crate::PAGE, Prot::READ | Prot::WRITE)
        .unwrap();
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    let (peer, retry) = jni::current_peer(&e).unwrap();
    assert_ne!(retry, native);
    check_group(&e, group, main, peer);
    e.set_ret(e.jvm).unwrap();
    jni::jvm_call(&mut e, 5).unwrap();
    e.cpu_clock.finish().unwrap();
}
