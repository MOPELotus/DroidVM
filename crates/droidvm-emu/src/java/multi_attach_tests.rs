//! Concurrent JNI attachment to the same bootstrap thread group.
use super::{arrays, thread_group, thread_peer_tests::enqueue_child, values::Value};
use crate::{
    jni,
    scheduler::{ResumeGate, Wait},
    strings, Engine, Error, RegisterARM64,
};

fn field(e: &Engine, object: u64, name: &str, ty: &str) -> Value {
    let instance = &e.java_instances.values[&object];
    instance.fields[&(instance.class.clone(), name.into(), ty.into())].clone()
}

fn check_group(e: &Engine, group: u64, expected: &[u64]) {
    let Value::Reference(members) = field(e, group, "threads", "[Ljava/lang/Thread;") else {
        panic!("missing members");
    };
    assert_eq!(
        field(e, group, "nthreads", "I"),
        Value::Int(expected.len() as i32)
    );
    assert_eq!(field(e, group, "nUnstartedThreads", "I"), Value::Int(0));
    for i in 0..4 {
        assert_eq!(
            arrays::get_reference(e, members, i as i32).unwrap(),
            expected.get(i).copied().unwrap_or(0)
        );
    }
    let counters = &e.java_methods.classes["java/lang/Thread"].fields;
    assert_eq!(
        counters[&("threadInitNumber".into(), "I".into())],
        Value::Int(expected.len() as i32 - 1)
    );
    assert_eq!(
        counters[&("threadSeqNumber".into(), "J".into())],
        Value::Long(expected.len() as i64)
    );
}

struct Waiter {
    tid: u32,
    tls: u64,
    native: u64,
    out: u64,
}

impl Waiter {
    fn park(e: &mut Engine, gate: &ResumeGate, group: u64) -> Self {
        crate::pthread::start(e).unwrap();
        let tid = e.current_tid;
        let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
        let out = e.alloc_data(crate::PAGE, crate::PAGE).unwrap();
        e.write(out, &[0xa5; 8]).unwrap();
        e.set_ret(e.jvm).unwrap();
        e.uc.reg_write(RegisterARM64::X1, out).unwrap();
        e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        assert!(matches!(jni::jvm_call(e, 4), Err(Error::MonitorBlocked(id)) if id == group));
        let native = e.read_u64(tls).unwrap();
        assert_ne!(native, 0);
        assert!(jni::current_peer(e).is_err());
        gate.park(e, Wait::Monitor(group), 0x4000).unwrap();
        assert!(e.scheduler.is_blocked(tid));
        Self {
            tid,
            tls,
            native,
            out,
        }
    }

    fn unpublished(&self, e: &Engine) {
        assert_eq!(e.read(self.out, 8).unwrap(), [0xa5; 8]);
        assert_eq!(e.read_u64(self.tls).unwrap(), self.native);
        assert_eq!(e.read(self.native + 12, 4).unwrap(), self.tid.to_le_bytes());
    }

    fn resume(&self, e: &mut Engine, index: i64) -> u64 {
        assert_eq!(e.current_tid, self.tid);
        self.unpublished(e);
        jni::jvm_call(e, 4).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        assert_eq!(jni::pending(e), None);
        let (peer, native) = jni::current_peer(e).unwrap();
        assert_eq!(native, self.native);
        assert_eq!(e.read_u64(self.tls).unwrap(), native);
        assert_eq!(
            e.read_u64(e.read_u64(self.out).unwrap() + 8).unwrap(),
            native
        );
        assert_eq!(
            field(e, peer, "nativePeer", "J"),
            Value::Long(native as i64)
        );
        assert_eq!(field(e, peer, "tid", "J"), Value::Long(index + 2));
        let Value::Reference(name) = field(e, peer, "name", "Ljava/lang/String;") else {
            panic!("missing thread name");
        };
        let expected = format!("Thread-{index}");
        assert_eq!(
            String::from_utf16(&strings::contents(e, name).unwrap()).unwrap(),
            expected
        );
        assert_eq!(e.thread_names.bytes(self.tid).unwrap(), expected.as_bytes());
        peer
    }

    fn fail_allocation(&self, e: &mut Engine) {
        assert_eq!(e.current_tid, self.tid);
        self.unpublished(e);
        let cursor = e.objects.next;
        e.objects.next = crate::DATA_ARENA + crate::ARENA_LIMIT;
        assert!(matches!(jni::jvm_call(e, 4), Err(Error::Allocation(_))));
        assert_eq!(e.objects.next, crate::DATA_ARENA + crate::ARENA_LIMIT);
        e.objects.next = cursor;
        assert_eq!(e.read_u64(self.tls).unwrap(), 0);
        assert!(e.read(self.native, 1).is_err());
        assert_eq!(e.read(self.out, 8).unwrap(), [0xa5; 8]);
        assert!(!jni::is_attached(e));
        assert_eq!(jni::pending(e), None);
    }
}

#[derive(Clone, Copy)]
enum First {
    Success,
    AllocationFailure,
    ReadOnlyOutput,
}

fn run_attach(first_result: First) {
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    let fail_first = !matches!(first_result, First::Success);
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let group = thread_group::main_group(&mut e).unwrap();
    let monitor = |e: &mut Engine, slot| {
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, group).unwrap();
        jni::guest_call(e, slot).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
    };
    monitor(&mut e, 217);
    enqueue_child(&mut e);
    enqueue_child(&mut e);
    let gate = ResumeGate::default();
    gate.rotate(&mut e).unwrap();
    let first = Waiter::park(&mut e, &gate, group);
    let second = Waiter::park(&mut e, &gate, group);
    assert_eq!(e.current_tid, e.process_id);
    assert_ne!(first.tid, second.tid);
    assert_ne!(first.tls, second.tls);
    assert_ne!(first.native, second.native);
    let mut members = vec![main];
    check_group(&e, group, &members);
    assert!(e.scheduler.is_blocked(first.tid));
    assert!(e.scheduler.is_blocked(second.tid));
    if matches!(first_result, First::ReadOnlyOutput) {
        e.uc.mem_protect(first.out, crate::PAGE, Prot::READ)
            .unwrap();
    }
    monitor(&mut e, 218);
    assert!(!e.scheduler.is_blocked(first.tid));
    assert!(e.scheduler.is_blocked(second.tid));

    gate.rotate(&mut e).unwrap();
    match first_result {
        First::Success => members.push(first.resume(&mut e, 0)),
        First::AllocationFailure => first.fail_allocation(&mut e),
        First::ReadOnlyOutput => {
            assert_eq!(e.current_tid, first.tid);
            first.unpublished(&e);
            assert!(matches!(
                jni::jvm_call(&mut e, 4),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
            assert_eq!(e.read(first.out, 8).unwrap(), [0xa5; 8]);
            assert!(e.read(first.native, 1).is_err());
            assert_eq!(e.scheduler.monitor_retry(), None);
        }
    }
    check_group(&e, group, &members);
    second.unpublished(&e);
    assert!(!e.scheduler.is_blocked(second.tid));
    // Main was already runnable when the first constructor released the group.
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, e.process_id);
    gate.rotate(&mut e).unwrap();
    let peer = second.resume(&mut e, i64::from(!fail_first));
    assert!(!members.contains(&peer));
    members.push(peer);
    check_group(&e, group, &members);
    gate.rotate(&mut e).unwrap();
    assert_eq!(e.current_tid, first.tid);
    if fail_first {
        assert_eq!(e.read_u64(first.tls).unwrap(), 0);
        assert!(!jni::is_attached(&e));
    } else {
        assert_eq!(jni::current_peer(&e).unwrap(), (members[1], first.native));
        assert_ne!(
            e.read_u64(first.out).unwrap(),
            e.read_u64(second.out).unwrap()
        );
    }
    e.cpu_clock.finish().unwrap();
}

#[test]
fn anonymous_attaches_wake_in_order_and_publish_distinct_peers() {
    run_attach(First::Success);
}

#[test]
fn resumed_allocation_failure_releases_group_for_second_attach() {
    run_attach(First::AllocationFailure);
}

#[test]
fn unwritable_first_output_hands_off_to_the_second_waiter() {
    run_attach(First::ReadOnlyOutput);
}
