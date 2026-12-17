//! Android 16 Thread.java:790–818 and ThreadGroup.java:878–921.
use super::{arrays, instances::Construction, thread_group, thread_peer, values::Value};
use crate::{strings, Engine};
use std::collections::HashSet;

const THREAD: &str = "java/lang/Thread";
const MEMBERS: &str = "[Ljava/lang/Thread;";

fn field<'a>(e: &'a Engine, object: u64, name: &str, descriptor: &str) -> &'a Value {
    let instance = &e.java_instances.values[&object];
    &instance.fields[&(instance.class.clone(), name.into(), descriptor.into())]
}

fn reference(e: &Engine, object: u64, name: &str, descriptor: &str) -> u64 {
    let Value::Reference(id) = field(e, object, name, descriptor) else {
        panic!("expected reference for {name}");
    };
    assert_ne!(*id, 0, "{name}");
    *id
}

#[test]
fn attached_peers_have_distinct_locks_contexts_and_java_ids() {
    let mut e = Engine::new().unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let mut fresh = HashSet::new();
    let explicit: Vec<_> = "worker-线程🦀".encode_utf16().collect();
    let names = [
        (Some(explicit.as_slice()), "worker-线程🦀"),
        (Some(&[]), ""),
        (None, "Thread-0"),
        (None, "Thread-1"),
    ];
    for (index, (name, expected)) in names.into_iter().enumerate() {
        let native = e.alloc_data(64, 8).unwrap();
        assert_ne!(native, 0);
        let daemon = index % 2 == 0;
        let priority = 7 - index as i32;
        let peer = thread_peer::create(&mut e, native, group, name, priority, daemon).unwrap();
        assert!(fresh.insert(peer));
        let instance = &e.java_instances.values[&peer];
        assert_eq!(instance.class, THREAD);
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains(THREAD));
        let text = reference(&e, peer, "name", "Ljava/lang/String;");
        assert_eq!(
            strings::contents(&e, text).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        for (key, ty, value) in [
            ("nativePeer", "J", Value::Long(native as i64)),
            ("group", "Ljava/lang/ThreadGroup;", Value::Reference(group)),
            ("priority", "I", Value::Int(priority)),
            ("daemon", "Z", Value::Boolean(daemon)),
            ("tid", "J", Value::Long(index as i64 + 1)),
            ("stackSize", "J", Value::Long(0)),
            ("started", "Z", Value::Boolean(false)),
            (
                "contextClassLoader",
                "Ljava/lang/ClassLoader;",
                Value::Reference(0),
            ),
            (
                "inheritableThreadLocals",
                "Ljava/lang/ThreadLocal$ThreadLocalMap;",
                Value::Reference(0),
            ),
        ] {
            assert_eq!(field(&e, peer, key, ty), &value, "{key}");
        }
        for (key, class) in [
            ("lock", "java/lang/Object"),
            ("blockerLock", "java/lang/Object"),
            (
                "inheritedAccessControlContext",
                "java/security/AccessControlContext",
            ),
        ] {
            let id = reference(&e, peer, key, &format!("L{class};"));
            assert!(fresh.insert(id), "reused {key}");
            let value = &e.java_instances.values[&id];
            assert_eq!(value.class, class);
            assert_eq!(value.construction, Construction::Complete);
        }
    }
    let counters = &e.java_methods.classes[THREAD].fields;
    assert_eq!(
        counters[&("threadInitNumber".into(), "I".into())],
        Value::Int(2)
    );
    assert_eq!(
        counters[&("threadSeqNumber".into(), "J".into())],
        Value::Long(4)
    );
}

#[test]
fn fifth_attached_peer_doubles_the_group_array_and_keeps_member_order() {
    let mut e = Engine::new().unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    assert_eq!(field(&e, group, "threads", MEMBERS), &Value::Reference(0));
    let mut peers = Vec::new();
    let mut initial = 0;
    for count in 1..=5 {
        let native = e.alloc_data(64, 8).unwrap();
        peers.push(thread_peer::create(&mut e, native, group, None, 5, false).unwrap());
        assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(count));
        assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
        let members = reference(&e, group, "threads", MEMBERS);
        assert_eq!(arrays::descriptor(&e, members), Some(MEMBERS));
        let capacity = if count <= 4 { 4 } else { 8 };
        assert_eq!(arrays::length(&e, members).unwrap(), capacity);
        if count == 1 {
            initial = members;
        }
        assert_eq!(members == initial, count <= 4);
        for index in 0..capacity {
            assert_eq!(
                arrays::get_reference(&e, members, index as i32).unwrap(),
                peers.get(index).copied().unwrap_or(0)
            );
        }
    }
}

#[test]
fn main_startup_joins_once_and_points_to_the_art_thread() {
    let mut e = Engine::new().unwrap();
    e.pthreads.main_nice = -1;
    let main = crate::jni::start_main(&mut e).unwrap();
    let tp = e.uc.reg_read(crate::RegisterARM64::TPIDR_EL0).unwrap();
    let native = e.read_u64(tp + 56).unwrap();
    assert_ne!(native, 0);
    assert_eq!(
        field(&e, main, "nativePeer", "J"),
        &Value::Long(native as i64)
    );
    assert_eq!(field(&e, main, "priority", "I"), &Value::Int(6));
    assert_eq!(field(&e, main, "daemon", "Z"), &Value::Boolean(false));
    assert_eq!(field(&e, main, "tid", "J"), &Value::Long(1));
    let name = reference(&e, main, "name", "Ljava/lang/String;");
    assert_eq!(
        String::from_utf16(&strings::contents(&e, name).unwrap()).unwrap(),
        "main"
    );
    let group = thread_group::main_group(&mut e).unwrap();
    assert_eq!(
        reference(&e, main, "group", "Ljava/lang/ThreadGroup;"),
        group
    );
    let next = e.objects.next;
    assert_eq!(crate::jni::start_main(&mut e).unwrap(), main);
    assert_eq!(e.objects.next, next);
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(1));
    let members = reference(&e, group, "threads", MEMBERS);
    assert_eq!(arrays::get_reference(&e, members, 0).unwrap(), main);
    crate::tls::install_test_context(&mut e, 17);
    assert!(crate::jni::start_main(&mut e).is_err());
    assert!(!crate::jni::is_attached(&e));
}

#[test]
fn destroyed_group_rejects_a_peer_before_consuming_a_name_or_id() {
    let mut e = Engine::new().unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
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
    let native = e.alloc_data(64, 8).unwrap();
    let Err(crate::Error::UncaughtJavaException { object }) =
        thread_peer::create(&mut e, native, group, None, 5, false)
    else {
        panic!("expected IllegalThreadStateException")
    };
    assert_eq!(crate::jni::pending(&e), Some(object));
    assert_eq!(
        crate::java::pending_exception_class(&e),
        Some("java/lang/IllegalThreadStateException")
    );
    assert!(crate::java::is_throwable(&mut e, object).unwrap());
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(0));
    assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
    assert_eq!(field(&e, group, "threads", MEMBERS), &Value::Reference(0));
    let counters = &e.java_methods.classes[THREAD].fields;
    assert_eq!(
        counters[&("threadInitNumber".into(), "I".into())],
        Value::Int(0)
    );
    assert_eq!(
        counters[&("threadSeqNumber".into(), "J".into())],
        Value::Long(0)
    );
}

pub(super) fn enqueue_child(e: &mut Engine) {
    let out = e.alloc_data(8, 8).unwrap();
    e.import_stub("pthread_create").unwrap();
    for (index, value) in [out, 0, 0x4000, 0].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
    }
    e.dispatch_host_import("pthread_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
}

pub(super) fn child(e: &mut Engine) {
    enqueue_child(e);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    crate::pthread::start(e).unwrap();
}

fn vm_call(e: &mut Engine, slot: u32, out: u64, arg: u64) -> Result<u64, crate::Error> {
    e.set_ret(e.jvm)?;
    e.uc.reg_write(crate::RegisterARM64::X1, out)?;
    e.uc.reg_write(crate::RegisterARM64::X2, arg)?;
    crate::jni::jvm_call(e, slot)?;
    e.reg(0)
}

#[test]
fn real_pthread_attach_daemon_detach_and_reattach_preserves_main_identity() {
    let mut e = Engine::new().unwrap();
    let main = crate::jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let array = reference(&e, group, "threads", MEMBERS);
    e.pthreads.main_nice = 13;
    let out = e.alloc_data(8, 8).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    let name = e.alloc_data(32, 8).unwrap();
    e.write(name, b"org.example.named-worker\0").unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, name).unwrap();
    e.write_u64(args + 16, 0).unwrap();
    child(&mut e);
    assert_eq!(vm_call(&mut e, 7, out, args).unwrap(), 0);
    let env = e.read_u64(out).unwrap();
    let (peer, native) = crate::jni::current_peer(&e).unwrap();
    assert_ne!(main, peer);
    assert_eq!(e.read(native + 16, 4).unwrap(), 1u32.to_le_bytes());
    assert_eq!(
        field(&e, peer, "nativePeer", "J"),
        &Value::Long(native as i64)
    );
    assert_eq!(field(&e, peer, "daemon", "Z"), &Value::Boolean(true));
    assert_eq!(field(&e, peer, "priority", "I"), &Value::Int(3));
    assert_eq!(
        e.thread_names.bytes(e.current_tid).unwrap(),
        b"le.named-worker"
    );
    let text = reference(&e, peer, "name", "Ljava/lang/String;");
    assert_eq!(
        String::from_utf16(&strings::contents(&e, text).unwrap()).unwrap(),
        "org.example.named-worker"
    );
    assert_eq!(vm_call(&mut e, 4, out, u64::MAX).unwrap(), 0);
    assert_eq!(e.read_u64(out).unwrap(), env);
    assert_eq!(arrays::get_reference(&e, array, 1).unwrap(), peer);
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(2));
    assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
    assert_eq!(field(&e, peer, "nativePeer", "J"), &Value::Long(0));
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(1));
    assert_eq!(arrays::get_reference(&e, array, 0).unwrap(), main);
    assert_eq!(arrays::get_reference(&e, array, 1).unwrap(), 0);
    assert!(e.read_u64(env).is_err());
    assert_eq!(vm_call(&mut e, 4, out, 0).unwrap(), 0);
    let (next, _) = crate::jni::current_peer(&e).unwrap();
    assert_ne!(next, peer);
    assert_eq!(field(&e, next, "daemon", "Z"), &Value::Boolean(false));
    assert_eq!(field(&e, next, "tid", "J"), &Value::Long(3));
    assert_eq!(e.thread_names.bytes(e.current_tid).unwrap(), b"Thread-0");
    assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
}

#[test]
fn bad_output_and_busy_join_monitor_do_not_partially_publish_or_remove_a_peer() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    assert!(vm_call(&mut e, 4, u64::MAX, 0).is_err());
    assert!(!crate::jni::is_attached(&e));
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(1));
    assert_eq!(vm_call(&mut e, 4, out, 0).unwrap(), 0);
    let (peer, native) = crate::jni::current_peer(&e).unwrap();
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;");
    let key = (
        "java/lang/Object".into(),
        "shadow$_monitor_".into(),
        "I".into(),
    );
    *e.java_instances
        .values
        .get_mut(&lock)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Int(1);
    assert!(vm_call(&mut e, 5, 0, 0).is_err());
    assert_eq!(crate::jni::current_peer(&e).unwrap(), (peer, native));
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(2));
    *e.java_instances
        .values
        .get_mut(&lock)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Int(0);
    assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
}

#[test]
fn removal_shifts_only_the_live_suffix_and_does_not_shrink_the_group() {
    let mut e = Engine::new().unwrap();
    let main = crate::jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let mut peers = vec![main];
    for _ in 0..4 {
        let native = e.alloc_data(64, 8).unwrap();
        peers.push(thread_peer::create(&mut e, native, group, None, 5, false).unwrap());
    }
    let array = reference(&e, group, "threads", MEMBERS);
    assert!(thread_group::remove_attached(&mut e, group, main).is_err());
    let removed = peers.remove(2);
    thread_group::remove_attached(&mut e, group, removed).unwrap();
    assert!(thread_group::remove_attached(&mut e, group, removed).is_err());
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(4));
    assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
    assert_eq!(reference(&e, group, "threads", MEMBERS), array);
    assert_eq!(arrays::length(&e, array).unwrap(), 8);
    for i in 0..8 {
        assert_eq!(
            arrays::get_reference(&e, array, i).unwrap(),
            peers.get(i as usize).copied().unwrap_or(0)
        );
    }
}

#[test]
fn unnamed_attach_allocation_failure_restores_group_counters_and_object_storage() {
    // Thread and its two locks fit. The next allocations are the generated
    // name and the access control context, each with a zero-length guest body.
    let header = (crate::jni::OBJ_HEADER + 15) & !15;
    for remaining in [3, 4] {
        let mut e = Engine::new().unwrap();
        let main = crate::jni::start_main(&mut e).unwrap();
        let group = thread_group::main_group(&mut e).unwrap();
        let members = reference(&e, group, "threads", MEMBERS);
        let main_fields = e.java_instances.values[&main].fields.clone();
        let out = e.alloc_data(8, 8).unwrap();
        e.write(out, &[0xa5; 8]).unwrap();
        child(&mut e);
        let slot = e.uc.reg_read(crate::RegisterARM64::TPIDR_EL0).unwrap() + 56;
        assert_eq!(e.read_u64(slot).unwrap(), 0);
        let saved = e.objects.next;
        let instances = e.java_instances.values.len();
        let limited = crate::DATA_ARENA + crate::ARENA_LIMIT - remaining * header;
        e.objects.next = limited;
        assert!(
            matches!(vm_call(&mut e, 4, out, 0), Err(crate::Error::Allocation(_))),
            "remaining headers: {remaining}"
        );

        assert_eq!(e.objects.next, limited);
        assert_eq!(e.java_instances.values.len(), instances);
        if remaining == 4 {
            assert!(!strings::is_string(&e, limited + 3 * header));
        }
        assert!(!crate::jni::is_attached(&e));
        assert_eq!(e.read_u64(slot).unwrap(), 0);
        assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
        assert_eq!(crate::jni::main_peer(&e), Some(main));
        assert_eq!(e.java_instances.values[&main].fields, main_fields);
        assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
        assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(1));
        let counters = &e.java_methods.classes[THREAD].fields;
        assert_eq!(
            counters[&("threadInitNumber".into(), "I".into())],
            Value::Int(0)
        );
        assert_eq!(
            counters[&("threadSeqNumber".into(), "J".into())],
            Value::Long(1)
        );
        assert_eq!(reference(&e, group, "threads", MEMBERS), members);
        assert_eq!(arrays::length(&e, members).unwrap(), 4);
        for (i, expected) in [main, 0, 0, 0].into_iter().enumerate() {
            assert_eq!(
                arrays::get_reference(&e, members, i as i32).unwrap(),
                expected
            );
        }

        e.objects.next = saved;
        assert_eq!(vm_call(&mut e, 4, out, 0).unwrap(), 0);
        let (peer, native) = crate::jni::current_peer(&e).unwrap();
        assert_eq!(e.read_u64(slot).unwrap(), native);
        assert_eq!(e.read_u64(e.read_u64(out).unwrap() + 8).unwrap(), native);
        assert_eq!(field(&e, peer, "tid", "J"), &Value::Long(2));
        let name = reference(&e, peer, "name", "Ljava/lang/String;");
        assert_eq!(
            String::from_utf16(&strings::contents(&e, name).unwrap()).unwrap(),
            "Thread-0"
        );
        assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), peer);
        assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
        assert_eq!(e.read_u64(slot).unwrap(), 0);
        assert_eq!(arrays::get_reference(&e, members, 0).unwrap(), main);
        assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), 0);
        assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(1));
    }
}

#[test]
fn failed_fifth_peer_array_growth_keeps_all_members_and_retries_once() {
    let mut e = Engine::new().unwrap();
    let main = crate::jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let original = reference(&e, group, "threads", MEMBERS);
    let out = e.alloc_data(8, 8).unwrap();
    let mut peers = vec![main];
    // Queue all four from the leader. FIFO rotation starts each child exactly once.
    for _ in 0..4 {
        enqueue_child(&mut e);
    }
    for i in 0..4 {
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        crate::pthread::start(&mut e).unwrap();
        if i < 3 {
            assert_eq!(vm_call(&mut e, 4, out, 0).unwrap(), 0);
            peers.push(crate::jni::current_peer(&e).unwrap().0);
        }
    }
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(4));
    assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
    assert_eq!(reference(&e, group, "threads", MEMBERS), original);
    assert_eq!(arrays::length(&e, original).unwrap(), 4);
    let slot = e.uc.reg_read(crate::RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let counters = e.java_methods.classes[THREAD].fields.clone();
    let instances = e.java_instances.values.len();
    let saved = e.objects.next;
    // Five headers fit the peer, two locks, name and context. The new Thread[8] cannot fit.
    let header = (crate::jni::OBJ_HEADER + 15) & !15;
    let limited = crate::DATA_ARENA + crate::ARENA_LIMIT - 5 * header;
    e.objects.next = limited;
    e.write(out, &[0xa5; 8]).unwrap();
    assert!(matches!(
        vm_call(&mut e, 4, out, 0),
        Err(crate::Error::Allocation(_))
    ));
    assert_eq!(e.objects.next, limited);
    assert_eq!(e.java_instances.values.len(), instances);
    assert_eq!(e.java_methods.classes[THREAD].fields, counters);
    assert!(!crate::jni::is_attached(&e));
    assert_eq!(e.read_u64(slot).unwrap(), 0);
    assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(4));
    assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
    assert_eq!(reference(&e, group, "threads", MEMBERS), original);
    for (i, &peer) in peers.iter().enumerate() {
        assert_eq!(arrays::get_reference(&e, original, i as i32).unwrap(), peer);
    }

    e.objects.next = saved;
    assert_eq!(vm_call(&mut e, 4, out, 0).unwrap(), 0);
    let (peer, native) = crate::jni::current_peer(&e).unwrap();
    peers.push(peer);
    assert_eq!(e.read_u64(slot).unwrap(), native);
    assert_eq!(field(&e, peer, "tid", "J"), &Value::Long(5));
    assert_eq!(e.thread_names.bytes(e.current_tid).unwrap(), b"Thread-3");
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(5));
    assert_eq!(field(&e, group, "nUnstartedThreads", "I"), &Value::Int(0));
    let expanded = reference(&e, group, "threads", MEMBERS);
    assert_ne!(expanded, original);
    assert_eq!(arrays::length(&e, expanded).unwrap(), 8);
    for i in 0..8 {
        assert_eq!(
            arrays::get_reference(&e, expanded, i).unwrap(),
            peers.get(i as usize).copied().unwrap_or(0)
        );
    }
    assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
    assert_eq!(arrays::get_reference(&e, expanded, 4).unwrap(), 0);
    assert_eq!(field(&e, group, "nthreads", "I"), &Value::Int(4));
}

#[test]
fn destroyed_main_group_rejects_both_native_attach_modes_and_allows_retry() {
    use crate::{jni, RegisterARM64};

    for slot in [4, 7] {
        let mut e = Engine::new().unwrap();
        let main = jni::start_main(&mut e).unwrap();
        let main_slot = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
        let main_native = e.read_u64(main_slot).unwrap();
        let main_fields = e.java_instances.values[&main].fields.clone();
        let group = thread_group::main_group(&mut e).unwrap();
        let members = reference(&e, group, "threads", MEMBERS);
        let out = e.alloc_data(16, 8).unwrap();
        child(&mut e);
        let child_slot = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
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
        let before = e.java_instances.values[&group].fields.clone();
        let counters = e.java_methods.classes[THREAD].fields.clone();
        e.write(out, &[0xa5; 16]).unwrap();
        assert_eq!(vm_call(&mut e, slot, out, 0).unwrap(), 0xffff_ffff);
        assert_eq!(e.read_u64(out).unwrap(), 0);
        assert_eq!(e.read(out + 8, 8).unwrap(), [0xa5; 8]);
        assert_eq!(jni::pending(&e), None);
        assert!(!jni::is_attached(&e));
        assert_eq!(e.read_u64(child_slot).unwrap(), 0);
        assert_eq!(e.read_u64(main_slot).unwrap(), main_native);
        assert_eq!(jni::main_peer(&e), Some(main));
        assert_eq!(e.java_instances.values[&main].fields, main_fields);
        assert_eq!(e.java_instances.values[&group].fields, before);
        assert_eq!(e.java_methods.classes[THREAD].fields, counters);
        for (i, expected) in [main, 0, 0, 0].into_iter().enumerate() {
            assert_eq!(
                arrays::get_reference(&e, members, i as i32).unwrap(),
                expected
            );
        }
        e.write_u64(out, u64::MAX).unwrap();
        assert_eq!(vm_call(&mut e, 6, out, 0x10006).unwrap(), 0xffff_fffe);
        assert_eq!(e.read_u64(out).unwrap(), 0);

        set_destroyed(&mut e, false);
        assert_eq!(vm_call(&mut e, slot, out, 0).unwrap(), 0);
        let (peer, native) = jni::current_peer(&e).unwrap();
        assert_eq!(e.read_u64(child_slot).unwrap(), native);
        assert_eq!(e.read_u64(e.read_u64(out).unwrap() + 8).unwrap(), native);
        assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), peer);
        assert_eq!(field(&e, peer, "daemon", "Z"), &Value::Boolean(slot == 7));
        assert_eq!(field(&e, peer, "tid", "J"), &Value::Long(2));
        assert_eq!(e.thread_names.bytes(e.current_tid).unwrap(), b"Thread-0");
        assert_eq!(vm_call(&mut e, 5, 0, 0).unwrap(), 0);
        assert_eq!(e.read_u64(child_slot).unwrap(), 0);
        assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), 0);
    }
}
