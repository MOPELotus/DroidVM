//! Exercise contended JNI monitors via the actual `AArch64` VM and environment tables.
use crate::{jni, scheduler::QUANTUM, Engine, Module, RegisterARM64};

// Both threads keep the shared block in x19. The first six u64s are VM,
// main env, global reference, child env, pthread handle and join result.
fn invoke(code: &mut Vec<u32>, env_offset: u32, slot: u32) {
    code.extend([
        0xf940_0260 | ((env_offset / 8) << 10), // ldr x0, [x19, #env_offset]
        0xf940_0a61,                            // ldr x1, [x19, #16]
        0xf940_0009,                            // ldr x9, [x0]
        0xf940_0129 | (slot << 10),             // ldr x9, [x9, #slot*8]
        0xd63f_0120,                            // blr x9
    ]);
}

fn monitor(code: &mut Vec<u32>, env_offset: u32, slot: u32, result_offset: u32) {
    invoke(code, env_offset, slot);
    code.push(0xb900_0260 | ((result_offset / 4) << 10)); // str w0, [x19, #result_offset]
}

fn sample_after_quantum(code: &mut Vec<u32>, offset: u32) {
    code.extend([
        0x2a17_03e9, // mov w9, w23 (QUANTUM)
        0x7100_0529, // subs w9, w9, #1
        0x54ff_ffe1, // b.ne .-4
        0xb940_4269, // ldr w9, [x19, #64] (shared progress)
        0xb900_0269 | ((offset / 4) << 10),
    ]);
}

fn attach_child() -> Vec<u32> {
    vec![
        0xa9bf_7bf3,
        0xaa00_03f3, // save x19/lr, x19 = arg
        0xf940_0260,
        0x9100_6261,
        0xaa1f_03e2, // vm, &child_env, NULL
        0xf940_0009,
        0xf940_1129,
        0xd63f_0120, // VM[4] AttachCurrentThread
        0xb900_3e60, // attach status at 60
    ]
}

fn detach_child(code: &mut Vec<u32>) {
    code.extend([
        0xf940_0260,
        0xf940_0009,
        0xf940_1529,
        0xd63f_0120, // VM[5] DetachCurrentThread
        0xb900_5e60, // detach status at 92
    ]);
}

fn child_entry(e: &mut Engine) -> u64 {
    let mut code = attach_child();
    code.extend([0x5280_0029, 0xb900_4269]); // progress = 1 (about to enter)
    monitor(&mut code, 24, 217, 84);
    code.extend([0x5280_0049, 0xb900_4269]); // progress = 2 (returned)
    monitor(&mut code, 24, 218, 88);
    detach_child(&mut code);
    code.extend([0xaa13_03e0, 0xa8c1_7bf3, 0xd65f_03c0]); // return arg
    e.words_stub(&code).unwrap()
}

#[test]
fn guest_monitor_contender_waits_until_last_recursive_exit() {
    run_contention(false);
}

#[test]
fn suspended_enter_keeps_object_alive_after_global_is_deleted() {
    run_contention(true);
}

fn create_child(code: &mut Vec<u32>) {
    code.extend([
        0x9100_8260,
        0xaa1f_03e1,
        0xaa15_03e2,
        0xaa13_03e3, // &handle, NULL, child, data
        0xd63f_0280,
        0xb900_3a60, // pthread_create, status at 56
    ]);
}

fn join_child(code: &mut Vec<u32>) {
    code.extend([
        0xf940_1260,
        0x9100_a261,
        0xd63f_02c0,
        0xb900_6260, // join(handle, &result)
        0x5280_00c0,
        0x72a0_0020,
        0xa8c1_7bfd,
        0xd65f_03c0, // return JNI 1.6
    ]);
}

fn main_entry(delete_global: bool) -> Vec<u32> {
    let mut code = vec![0xa9bf_7bfd]; // save fp/lr
    monitor(&mut code, 8, 217, 48);
    monitor(&mut code, 8, 217, 52);
    create_child(&mut code);
    sample_after_quantum(&mut code, 68);
    monitor(&mut code, 8, 218, 76);
    sample_after_quantum(&mut code, 72);
    if delete_global {
        // The sleeping thread has already decoded the original global.
        // Both explicit exits use a fresh handle for the same object.
        monitor(&mut code, 8, 22, 100); // DeleteGlobalRef
        code.extend([
            0xf940_3669, // ldr x9, [x19, #104]
            0xf900_0a69, // str x9, [x19, #16]
        ]);
    }
    monitor(&mut code, 8, 218, 80);
    join_child(&mut code);
    code
}

fn fixture(delete_global: bool) -> (Engine, u64, u64, u64) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, main).unwrap();
    jni::call(&mut e, 21).unwrap(); // NewGlobalRef
    let global = e.reg(0).unwrap();
    assert_ne!(global, main);
    assert_eq!(jni::resolve_reference(&e, global).unwrap(), main);

    let data = e.alloc_data(128, 8).unwrap();
    e.write(data, &[0xcc; 128]).unwrap();
    e.write_u64(data, e.jvm).unwrap();
    e.write_u64(data + 8, env).unwrap();
    e.write_u64(data + 16, global).unwrap();
    if delete_global {
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, main).unwrap();
        jni::call(&mut e, 21).unwrap();
        let replacement = e.reg(0).unwrap();
        assert_ne!(replacement, global);
        e.write_u64(data + 104, replacement).unwrap();
    }
    (e, data, main, global)
}

fn run_guest(e: &mut Engine, data: u64, child: u64, code: &[u32]) {
    let create = e.import_stub("pthread_create").unwrap();
    let join = e.import_stub("pthread_join").unwrap();
    for (reg, value) in [
        (19, data),
        (20, create),
        (21, child),
        (22, join),
        (23, QUANTUM as u64),
    ] {
        e.uc.reg_write(crate::reg_x(reg), value).unwrap();
    }
    let base = e.words_stub(code).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload_with_budget(
        &Module {
            name: "monitor-contention.so".into(),
            base,
            size: code.len() as u64 * 4,
        },
        QUANTUM * 8,
    )
    .unwrap();

    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(e.pthreads.live_count(), 1);
    assert!(!e.scheduler.has_ready());
    assert_eq!(e.jni_state.environments.len(), 1);
}

fn run_contention(delete_global: bool) {
    let (mut e, data, main, global) = fixture(delete_global);
    let child = child_entry(&mut e);
    run_guest(&mut e, data, child, &main_entry(delete_global));
    let word =
        |offset: u64| i32::from_le_bytes(e.read(data + offset, 4).unwrap().try_into().unwrap());
    for (offset, operation) in [
        (48, "main enter"),
        (52, "recursive enter"),
        (56, "pthread_create"),
        (60, "AttachCurrentThread"),
        (76, "first exit"),
        (80, "final exit"),
        (84, "child enter"),
        (88, "child exit"),
        (92, "DetachCurrentThread"),
        (96, "pthread_join"),
    ] {
        assert_eq!(word(offset), 0, "{operation}");
    }
    assert_eq!(word(68), 1, "child blocked at depth two");
    assert_eq!(word(72), 1, "child still blocked at depth one");
    assert_eq!(word(64), 2, "child entered after final release");
    assert_eq!(e.read_u64(data + 40).unwrap(), data);
    if delete_global {
        assert!(jni::resolve_reference(&e, global).is_err());
        assert_eq!(
            jni::resolve_reference(&e, e.read_u64(data + 16).unwrap()).unwrap(),
            main
        );
    }
}

fn wait_for_progress(code: &mut Vec<u32>, expected: u32) {
    code.extend([
        0xb940_4269,                    // ldr w9, [x19, #64]
        0x7100_013f | (expected << 10), // cmp w9, #expected
        0x54ff_ffc1,                    // b.ne .-8
    ]);
}

#[test]
fn detach_releases_recursive_monitor_and_wakes_main_before_pthread_exit() {
    let (mut e, data, _, _) = fixture(false);
    e.write_u32(data + 64, 0).unwrap();
    e.write_u32(data + 100, u32::try_from(QUANTUM).unwrap())
        .unwrap();

    let mut child = attach_child();
    monitor(&mut child, 24, 217, 84);
    monitor(&mut child, 24, 217, 88);
    child.extend([0x5280_0029, 0xb900_4269]); // 1: child owns both entries
    wait_for_progress(&mut child, 2);
    child.extend([
        0xf81f_0ff7, // str x23, [sp, #-16]!
        0xb940_6677, // ldr w23, [x19, #100] (QUANTUM)
    ]);
    sample_after_quantum(&mut child, 68);
    child.extend([
        0xf841_07f7, // ldr x23, [sp], #16
        0x5280_0069,
        0xb900_4269, // 3: about to detach without MonitorExit
    ]);
    detach_child(&mut child);
    // A wakeup delayed until pthread exit would deadlock this handshake.
    wait_for_progress(&mut child, 4);
    child.extend([0xaa13_03e0, 0xa8c1_7bf3, 0xd65f_03c0]);
    let entry = e.words_stub(&child).unwrap();

    let mut main = vec![0xa9bf_7bfd];
    create_child(&mut main);
    wait_for_progress(&mut main, 1);
    main.extend([0x5280_0049, 0xb900_4269]); // 2: main attempts entry
    monitor(&mut main, 8, 217, 48);
    main.extend([0xb940_4269, 0xb900_4a69]); // snapshot progress at 72
    monitor(&mut main, 8, 218, 76);
    main.extend([0x5280_0089, 0xb900_4269]); // 4: main entered and released
    join_child(&mut main);
    run_guest(&mut e, data, entry, &main);

    let word =
        |offset: u64| i32::from_le_bytes(e.read(data + offset, 4).unwrap().try_into().unwrap());
    for (offset, operation) in [
        (56, "pthread_create"),
        (60, "AttachCurrentThread"),
        (84, "child enter"),
        (88, "child recursive enter"),
        (92, "DetachCurrentThread"),
        (48, "main enter"),
        (76, "main exit"),
        (96, "pthread_join"),
    ] {
        assert_eq!(word(offset), 0, "{operation}");
    }
    assert_eq!(word(68), 2, "main blocked before detach");
    assert_eq!(word(72), 3, "main acquired during detach");
    assert_eq!(word(64), 4, "main released before child returned");
    assert_eq!(e.read_u64(data + 40).unwrap(), data);
}

fn object_method(e: &mut Engine, name: &str, descriptor: &str) -> u64 {
    let class = e.intern_class("java/lang/Object").unwrap();
    let [method, signature] = [name, descriptor].map(|s| {
        let bytes = format!("{s}\0");
        let ptr = e.alloc_data(bytes.len() as u64, 8).unwrap();
        e.write(ptr, bytes.as_bytes()).unwrap();
        ptr
    });
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    e.uc.reg_write(RegisterARM64::X3, signature).unwrap();
    jni::call(e, 33).unwrap();
    assert_eq!(jni::pending(e), None);
    let id = e.reg(0).unwrap();
    assert_ne!(id, 0, "{name}{descriptor}");
    id
}

fn run_wait_notify(name: &str) {
    let (mut e, data, _, _) = fixture(false);
    let wait = object_method(&mut e, "wait", "()V");
    let notify = object_method(&mut e, name, "()V");
    e.write_u32(data + 64, 1).unwrap();
    e.write_u32(data + 100, u32::try_from(QUANTUM).unwrap())
        .unwrap();
    e.write_u64(data + 104, wait).unwrap();
    e.write_u64(data + 112, notify).unwrap();

    let mut child = attach_child();
    monitor(&mut child, 24, 217, 84);
    child.push(0xf940_3a62); // ldr x2, [x19, #112]
    invoke(&mut child, 24, 61); // CallVoidMethod(global, notify)
    monitor(&mut child, 24, 228, 120); // ExceptionCheck
    child.extend([0xf81f_0ff7, 0xb940_6677]); // save x23 and load QUANTUM
    sample_after_quantum(&mut child, 68);
    child.extend([
        0xf841_07f7, // restore x23
        0x5280_0049,
        0xb900_4269, // 2: about to release
    ]);
    monitor(&mut child, 24, 218, 88);
    wait_for_progress(&mut child, 3); // wait must return before detach
    detach_child(&mut child);
    child.extend([0xaa13_03e0, 0xa8c1_7bf3, 0xd65f_03c0]);
    let entry = e.words_stub(&child).unwrap();

    let mut main = vec![0xa9bf_7bfd];
    monitor(&mut main, 8, 217, 48);
    monitor(&mut main, 8, 217, 52);
    create_child(&mut main);
    main.push(0xf940_3662); // ldr x2, [x19, #104]
    invoke(&mut main, 8, 61); // CallVoidMethod(global, wait)
    main.extend([
        0xb940_4269,
        0xb900_4a69, // snapshot progress on return
        0x5280_0069,
        0xb900_4269, // 3: wait returned
    ]);
    monitor(&mut main, 8, 228, 124); // ExceptionCheck
    monitor(&mut main, 8, 218, 76);
    monitor(&mut main, 8, 218, 80);
    join_child(&mut main);
    run_guest(&mut e, data, entry, &main);

    let word =
        |offset: u64| i32::from_le_bytes(e.read(data + offset, 4).unwrap().try_into().unwrap());
    for (offset, operation) in [
        (48, "main enter"),
        (52, "recursive enter"),
        (56, "pthread_create"),
        (60, "AttachCurrentThread"),
        (84, "child enter"),
        (120, "notification exception"),
        (88, "child exit"),
        (124, "wait exception"),
        (76, "first restored exit"),
        (80, "final restored exit"),
        (92, "DetachCurrentThread"),
        (96, "pthread_join"),
    ] {
        assert_eq!(word(offset), 0, "{name}: {operation}");
    }
    assert_eq!(word(68), 1, "wait returned while notifier still owned lock");
    assert_eq!(word(72), 2, "wait returned before notifier released lock");
    assert_eq!(word(64), 3);
    assert_eq!(e.read_u64(data + 40).unwrap(), data);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn guest_wait_restores_recursion_after_notifier_releases_monitor() {
    run_wait_notify("notify");
}

#[test]
fn guest_wait_restores_recursion_after_notify_all_releases_monitor() {
    run_wait_notify("notifyAll");
}

#[cfg(target_os = "linux")]
#[test]
fn timed_wait_replays_without_a_ready_peer_and_restores_both_entries() {
    for (descriptor, ms, ns) in [("(J)V", 2, 0), ("(JI)V", 0, 999_999)] {
        let (mut e, data, _, _) = fixture(false);
        let wait = object_method(&mut e, "wait", descriptor);
        e.write_u64(data + 104, wait).unwrap();
        e.write_u64(data + 112, ms).unwrap();
        e.write_u64(data + 120, ns).unwrap();
        let mut code = vec![0xa9bf_7bfd];
        monitor(&mut code, 8, 217, 48);
        monitor(&mut code, 8, 217, 52);
        code.extend([0xf940_3662, 0xf940_3a63, 0xf940_3e64]); // x2=method, x3=ms, x4=ns
        invoke(&mut code, 8, 61);
        monitor(&mut code, 8, 228, 56);
        monitor(&mut code, 8, 218, 76);
        monitor(&mut code, 8, 218, 80);
        code.extend([0x5280_00c0, 0x72a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
        let before = crate::cond_deadline::now().unwrap();
        run_guest(&mut e, data, 0, &code);
        assert!(crate::cond_deadline::now().unwrap() - before >= i128::from(ms * 1_000_000 + ns));
        assert!(!e.scheduler.has_timers());
        assert_eq!(jni::pending(&e), None);
        for offset in [48, 52, 56, 76, 80] {
            assert_eq!(e.read(data + offset, 4).unwrap(), [0; 4]);
        }
    }
}

#[test]
fn unschedulable_wait_preserves_error_and_restores_jni_monitor_ownership() {
    let (mut e, data, main, global) = fixture(false);
    let wait = object_method(&mut e, "wait", "()V");
    e.uc.reg_write(RegisterARM64::X19, data).unwrap();
    e.write_u64(data + 104, wait).unwrap();
    let mut code = vec![0xa9bf_7bfd];
    monitor(&mut code, 8, 217, 48);
    monitor(&mut code, 8, 217, 52);
    code.push(0xf940_3662);
    invoke(&mut code, 8, 61);
    code.extend([0x5280_00c0, 0x72a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
    let base = e.words_stub(&code).unwrap();
    e.export("JNI_OnLoad", base);
    let module = Module {
        name: "unresolvable-wait.so".into(),
        base,
        size: code.len() as u64 * 4,
    };
    for _ in 0..2 {
        assert!(
            matches!(e.run_onload(&module), Err(crate::Error::ObjectWaitBlocked(object)) if object == main)
        );
        assert!(!e.scheduler.has_timers());
        assert!(!e.scheduler.is_blocked(e.process_id));
        let env = e.read_u64(data + 8).unwrap();
        for _ in 0..2 {
            e.set_ret(env).unwrap();
            e.uc.reg_write(RegisterARM64::X1, global).unwrap();
            jni::guest_call(&mut e, 218).unwrap();
            assert_eq!(e.reg(0).unwrap(), 0);
        }
        assert_eq!(jni::pending(&e), None);
    }
}

// Return to the host while the child is still either runnable or parked.
// Keeping all three entries in one engine preserves its real CPU context.
fn detach_phase(e: &mut Engine, data: u64, child: u64, mut code: Vec<u32>) {
    let create = e.import_stub("pthread_create").unwrap();
    for (reg, value) in [(19, data), (20, create), (21, child), (23, QUANTUM as u64)] {
        e.uc.reg_write(crate::reg_x(reg), value).unwrap();
    }
    code.extend([0x5280_00c0, 0x72a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
    let base = e.words_stub(&code).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload_with_budget(
        &Module {
            name: "detach-phase.so".into(),
            base,
            size: code.len() as u64 * 4,
        },
        QUANTUM * 8,
    )
    .unwrap();
    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(e.pthreads.live_count(), 2);
    assert_eq!(e.jni_state.environments.len(), 2);
    assert_eq!(jni::pending(e), None);
}

fn peer_alive(e: &mut Engine, peer: u64) -> bool {
    let class = e.intern_class("java/lang/Thread").unwrap();
    let [name, sig] = ["isAlive", "()Z"].map(|text| {
        let s = format!("{text}\0");
        let p = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(p, s.as_bytes()).unwrap();
        p
    });
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, name).unwrap();
    e.uc.reg_write(RegisterARM64::X3, sig).unwrap();
    jni::call(e, 33).unwrap();
    let method = e.reg(0).unwrap();
    assert_ne!(method, 0);
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, peer).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    jni::call(e, 37).unwrap();
    assert_eq!(jni::pending(e), None);
    e.reg(0).unwrap() != 0
}

#[test]
fn detach_blocks_on_private_thread_lock_until_final_release() {
    let (mut e, data, _, _) = fixture(false);
    e.write_u32(data + 64, 0).unwrap();
    let mut child = attach_child();
    child.extend([0x5280_0029, 0xb900_4269]); // 1: attached
    wait_for_progress(&mut child, 2);
    child.extend([0x5280_0069, 0xb900_4269]); // 3: about to detach
    detach_child(&mut child);
    child.extend([
        0x5280_0089,
        0xb900_4269, // 4: VM[5] returned
        0xaa13_03e0,
        0xa8c1_7bf3,
        0xd65f_03c0,
    ]);
    let entry = e.words_stub(&child).unwrap();

    let mut launch = vec![0xa9bf_7bfd];
    create_child(&mut launch);
    wait_for_progress(&mut launch, 1);
    detach_phase(&mut e, data, entry, launch);
    assert!(e.scheduler.has_ready());
    let (&tid, record) = e
        .jni_state
        .environments
        .iter()
        .find(|(tid, _)| **tid != e.process_id)
        .unwrap();
    let peer = record.java_peer.unwrap();
    let native = record.thread();
    assert!(peer_alive(&mut e, peer));
    // Fixture access only. Thread.lock is not a public bootstrap JNI field.
    let lock = crate::java::test_thread_lock(&e, peer);
    assert_ne!(lock, peer);
    e.set_ret(e.read_u64(data + 8).unwrap()).unwrap();
    e.uc.reg_write(RegisterARM64::X1, lock).unwrap();
    jni::call(&mut e, 21).unwrap();
    let global = e.reg(0).unwrap();
    assert_eq!(jni::resolve_reference(&e, global).unwrap(), lock);
    e.write_u64(data + 16, global).unwrap();

    let mut contend = vec![0xa9bf_7bfd];
    monitor(&mut contend, 8, 217, 48);
    monitor(&mut contend, 8, 217, 52);
    contend.extend([0x5280_0049, 0xb900_4269]); // 2: main holds both entries
    sample_after_quantum(&mut contend, 68);
    monitor(&mut contend, 8, 218, 76);
    sample_after_quantum(&mut contend, 72);
    detach_phase(&mut e, data, entry, contend);
    for offset in [68, 72] {
        assert_eq!(e.read(data + offset, 4).unwrap(), 3_u32.to_le_bytes());
    }
    assert_eq!(e.read(data + 92, 4).unwrap(), [0xcc; 4]);
    assert!(e.scheduler.is_blocked(tid));
    assert!(e.scheduler.waiting_for_monitor(tid));
    assert!(!e.scheduler.has_ready());
    assert_eq!(
        e.jni_state.environments[&tid].detach,
        Some(crate::java::monitor::Detach::Join(lock))
    );
    assert_eq!(e.read(native + 3, 1).unwrap(), [super::peer::BLOCKED]);
    // Thread::Destroy has already cleared nativePeer before entering the lock.
    assert!(!peer_alive(&mut e, peer));

    let mut release = vec![0xa9bf_7bfd];
    monitor(&mut release, 8, 218, 80);
    join_child(&mut release);
    run_guest(&mut e, data, entry, &release);
    for offset in [48, 52, 56, 60, 76, 80, 92, 96] {
        assert_eq!(
            e.read(data + offset, 4).unwrap(),
            [0; 4],
            "status at {offset}"
        );
    }
    assert_eq!(e.read(data + 64, 4).unwrap(), 4_u32.to_le_bytes());
    assert_eq!(e.read_u64(data + 40).unwrap(), data);
    assert!(!e.scheduler.is_blocked(tid));
    assert!(!e.scheduler.waiting_for_monitor(tid));
    assert!(!e.jni_state.environments.contains_key(&tid));
    assert!(e.read(native, 1).is_err());
    assert_eq!(jni::pending(&e), None);
}

fn global_reference(e: &mut Engine, env: u64, object: u64) -> u64 {
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::call(e, 21).unwrap();
    let global = e.reg(0).unwrap();
    assert_eq!(jni::resolve_reference(e, global).unwrap(), object);
    global
}

fn group_attach_child(e: &mut Engine, data: u64, env: u64) -> u64 {
    let class = e.intern_class("java/lang/Thread").unwrap();
    let global = global_reference(e, env, class);
    let [name, sig] = ["currentThread", "()Ljava/lang/Thread;"].map(|text| {
        let s = format!("{text}\0");
        let p = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(p, s.as_bytes()).unwrap();
        p
    });
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, name).unwrap();
    e.uc.reg_write(RegisterARM64::X3, sig).unwrap();
    jni::call(e, 113).unwrap();
    let method = e.reg(0).unwrap();
    assert_ne!(method, 0);
    e.write_u64(data + 104, global).unwrap();
    e.write_u64(data + 112, method).unwrap();

    // A retry must finish creating the Java peer, not merely return the
    // installed native environment through the already-attached path.
    let mut code = attach_child();
    code.extend([
        0xf940_0e60, // ldr x0, [x19, #24] (child env)
        0xf940_3661, // ldr x1, [x19, #104] (global Thread class)
        0xf940_3a62, // ldr x2, [x19, #112] (currentThread method)
        0xf940_0009,
        0xf940_0129 | (114 << 10),
        0xd63f_0120, // CallStaticObjectMethod
        0xaa00_03e1, // mov x1, x0
        0xf940_0e60,
        0xf940_0009,
        0xf940_0129 | (21 << 10),
        0xd63f_0120, // NewGlobalRef survives detach
        0xf900_3e60, // str x0, [x19, #120]
    ]);
    monitor(&mut code, 24, 228, 84);
    detach_child(&mut code);
    code.extend([0xaa13_03e0, 0xa8c1_7bf3, 0xd65f_03c0]);
    e.words_stub(&code).unwrap()
}

fn assert_attach_parked(e: &Engine, data: u64, tid: u32, expected_env: u64) {
    assert!(e.scheduler.is_blocked(tid));
    assert!(e.scheduler.waiting_for_monitor(tid));
    assert!(!e.scheduler.has_ready());
    let record = e.jni_state.environments[&tid];
    assert_eq!(record.env, expected_env);
    assert_eq!(e.read_u64(record.env + 8).unwrap(), record.thread());
    assert_eq!(
        e.read(record.thread() + 3, 1).unwrap(),
        [super::peer::BLOCKED]
    );
    assert_eq!(e.read(data + 24, 8).unwrap(), [0xcc; 8]); // JNIEnv** untouched
    for offset in [60, 84, 92] {
        assert_eq!(e.read(data + offset, 4).unwrap(), [0xcc; 4]);
    }
}

#[test]
fn attach_waits_for_the_final_main_group_monitor_release() {
    let (mut e, data, main, _) = fixture(false);
    let group = crate::java::test_main_group(&mut e);
    let env = e.read_u64(data + 8).unwrap();
    let global = global_reference(&mut e, env, group);
    e.write_u64(data + 16, global).unwrap();
    let child = group_attach_child(&mut e, data, env);

    let mut launch = vec![0xa9bf_7bfd];
    monitor(&mut launch, 8, 217, 48);
    monitor(&mut launch, 8, 217, 52);
    create_child(&mut launch);
    sample_after_quantum(&mut launch, 68);
    detach_phase(&mut e, data, child, launch);
    let (&tid, record) = e
        .jni_state
        .environments
        .iter()
        .find(|(tid, _)| **tid != e.process_id)
        .unwrap();
    let installed = record.env;
    let native = record.thread();
    assert_ne!(installed, env);
    assert_attach_parked(&e, data, tid, installed);

    let mut partial = vec![0xa9bf_7bfd];
    monitor(&mut partial, 8, 218, 76);
    sample_after_quantum(&mut partial, 72);
    detach_phase(&mut e, data, child, partial);
    assert_attach_parked(&e, data, tid, installed);

    let mut release = vec![0xa9bf_7bfd];
    monitor(&mut release, 8, 218, 80);
    join_child(&mut release);
    run_guest(&mut e, data, child, &release);
    for offset in [48, 52, 56, 60, 76, 80, 84, 92, 96] {
        assert_eq!(
            e.read(data + offset, 4).unwrap(),
            [0; 4],
            "status at {offset}"
        );
    }
    assert_eq!(e.read_u64(data + 24).unwrap(), installed);
    assert_eq!(e.read_u64(data + 40).unwrap(), data);
    let peer = jni::resolve_reference(&e, e.read_u64(data + 120).unwrap()).unwrap();
    assert_ne!(peer, 0);
    assert_ne!(peer, main);
    assert!(!peer_alive(&mut e, peer));
    assert!(!e.scheduler.is_blocked(tid));
    assert!(!e.scheduler.waiting_for_monitor(tid));
    assert!(!e.jni_state.environments.contains_key(&tid));
    for pointer in [installed, native, e.read_u64(data + 32).unwrap()] {
        assert!(e.read(pointer, 1).is_err());
    }
    assert_eq!(jni::pending(&e), None);
}
