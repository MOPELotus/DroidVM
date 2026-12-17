//! Guest-visible ordering in bionic `pthread_exit.cpp` and `__cxa_thread_atexit_impl.cpp`.
use super::*;

const RESULT: u64 = 0xdead_1234_8765_4321;
const OUT: u64 = 136;
const SNAPSHOTS: u64 = 144;

// Each callback appends a nibble to the log and records the live destructor
// head and return_value. A, B, C are thread_local, D is cleanup, E is TSD.
fn callback(e: &mut Engine, tag: u32) -> u64 {
    let mut code = vec![
        0xf940_0009,                       // ldr x9, [x0]
        0xd37c_ed29,                       // lsl x9, x9, #4
        0x9100_0129 | (tag << 10),         // add x9, x9, #tag
        0xf900_0009,                       // str x9, [x0]
        0xf940_040a,                       // ldr x10, [x0, #8] (pthread_t)
        0xf940_754b,                       // ldr x11, [x10, #232]
        0xf940_394c,                       // ldr x12, [x10, #112]
        0xa909_300b + ((tag - 0xa) << 16), // stp x11, x12, [x0, #144 + 16*i]
    ];
    if tag == 0xb {
        // B tail-calls __cxa_thread_atexit_impl(C, data, nullptr). The
        // original LR still points to the guest's exit continuation.
        code.extend([
            0xaa00_03e1, // mov x1, x0
            0xf940_0809, // ldr x9, [x0, #16]
            0xf940_1400, // ldr x0, [x0, #40]
            0xaa1f_03e2, // mov x2, xzr
            0xd61f_0120, // br x9
        ]);
    } else {
        code.push(0xd65f_03c0);
    }
    e.words_stub(&code).unwrap()
}

fn start(e: &mut Engine, explicit_exit: bool) -> (u64, u64) {
    let data = e.alloc_data(224, 8).unwrap();
    e.write(data, &[0; 224]).unwrap();
    e.write(data + SNAPSHOTS, &[0xff; 80]).unwrap();
    let register = e.import_stub("__cxa_thread_atexit_impl").unwrap();
    let push = e.import_stub("__pthread_cleanup_push").unwrap();
    let set = e.import_stub("pthread_setspecific").unwrap();
    let exit = if explicit_exit {
        e.import_stub("pthread_exit").unwrap()
    } else {
        0
    };
    for (off, ptr) in [
        (16, register),
        (24, callback(e, 0xa)),
        (32, callback(e, 0xb)),
        (40, callback(e, 0xc)),
        (48, push),
        (56, callback(e, 0xd)),
        (64, set),
        (80, exit),
        (128, RESULT),
        (OUT, 0xfeed),
    ] {
        e.write_u64(data + off, ptr).unwrap();
    }
    let tsd = callback(e, 0xe);
    e.set_ret(data + 72).unwrap();
    e.uc.reg_write(RegisterARM64::X1, tsd).unwrap();
    e.dispatch_host_import("pthread_key_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let routine = e
        .words_stub(&[
            0xa9bf_7bf3,
            0xaa00_03f3, // save x19/LR and keep data in x19
            0xb940_4a60,
            0xaa13_03e1,
            0xf940_2269,
            0xd63f_0120,
            0x3500_0000, // setspecific(key, data), spin on error
            0x9101_8260,
            0xf940_1e61,
            0xaa13_03e2,
            0xf940_1a69,
            0xd63f_0120, // cleanup_push(data+96, D, data)
            0xf940_0e60,
            0xaa13_03e1,
            0xaa1f_03e2,
            0xf940_0a69,
            0xd63f_0120,
            0x3500_0000, // register(A, data, nullptr)
            0xf940_0669,
            0xf940_7529,
            0xf900_3e69, // remember A's node at data+120
            0xf940_1260,
            0xaa13_03e1,
            0xaa1f_03e2,
            0xf940_0a69,
            0xd63f_0120,
            0x3500_0000, // register(B, data, nullptr)
            0xf940_4260,
            0xf940_2a69,
            0xa8c1_7bf3,
            0xb400_0049,
            0xd61f_0120,
            0xd65f_03c0, // pthread_exit(RESULT) or return RESULT
        ])
        .unwrap();
    let p = spawn(e, 0, routine, data);
    e.write_u64(data + 8, p).unwrap();
    (p, data)
}

#[test]
fn thread_local_callbacks_drain_new_registrations_before_cleanup_and_tsd() {
    for explicit_exit in [false, true] {
        let mut e = Engine::new().unwrap();
        let main = tls::current_thread(&e).unwrap();
        let (p, data) = start(&mut e, explicit_exit);
        join_guest(&mut e, p, data + OUT).unwrap();
        assert_eq!(e.read_u64(data).unwrap(), 0x000b_cade);
        assert_eq!(e.read_u64(data + OUT).unwrap(), RESULT);
        assert_eq!(e.read_u64(main + 232).unwrap(), 0);
        let a = e.read_u64(data + 120).unwrap();
        assert_ne!(a, 0);
        // In callback-ID order. B and C must both see A as the next
        // pending callback. Only cleanup and TSD see the published result.
        for (i, (head, result)) in [(0, 0), (a, 0), (a, 0), (0, RESULT), (0, RESULT)]
            .into_iter()
            .enumerate()
        {
            let slot = data + SNAPSHOTS + 16 * i as u64;
            assert_eq!(e.read_u64(slot).unwrap(), head);
            assert_eq!(e.read_u64(slot + 8).unwrap(), result);
        }
    }
}

#[test]
fn abort_in_thread_local_callback_preserves_pending_head_and_unpublished_result() {
    let mut e = Engine::new().unwrap();
    let (p, data) = start(&mut e, false);
    let abort = e.import_stub("abort").unwrap();
    e.write_u64(data + 32, abort).unwrap();
    assert!(matches!(
        join_guest(&mut e, p, data + OUT),
        Err(Error::GuestAbort(_))
    ));
    let a = e.read_u64(data + 120).unwrap();
    assert_ne!(a, 0);
    assert_eq!(e.read_u64(p + 232).unwrap(), a);
    assert_eq!(e.read_u64(p + 112).unwrap(), 0);
    assert_eq!(e.read_u64(p + 88).unwrap(), data + 96);
    assert_eq!(e.read_u64(data + OUT).unwrap(), 0xfeed);
    assert_eq!(e.read_u64(data).unwrap(), 0);
    assert_eq!(state(&e, p).unwrap(), JOINED);
    assert!(!e.scheduler.has_ready());
}

#[test]
fn child_destructors_never_consume_each_other_or_the_main_thread_list() {
    let mut e = Engine::new().unwrap();
    let main = tls::current_thread(&e).unwrap();
    let routine = e.words_stub(&[0xd65f_03c0]).unwrap();
    for (i, v) in [routine, 0x1234, 0].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), v).unwrap();
    }
    e.dispatch_host_import("__cxa_thread_atexit_impl").unwrap();
    let head = e.read_u64(main + 232).unwrap();
    let children = [start(&mut e, true), start(&mut e, false)];
    for (thread, data) in children {
        join_guest(&mut e, thread, data + OUT).unwrap();
        assert_eq!(e.read_u64(data).unwrap(), 0x000b_cade);
        assert_eq!(e.read_u64(data + OUT).unwrap(), RESULT);
        assert_eq!(e.read_u64(main + 232).unwrap(), head);
        assert_eq!(e.read_u64(head + 8).unwrap(), 0x1234);
        assert!(e.pthreads.dtors.owns(head));
    }
    for (_, data) in children {
        assert!(!e.pthreads.dtors.owns(e.read_u64(data + 120).unwrap()));
    }
}
