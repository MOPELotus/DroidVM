//! `AArch64` child calls the guest VM table before returning through pthread exit.
use crate::{jni, scheduler::QUANTUM, Engine, Error, Module};
use unicorn_engine::uc_error;

#[test]
fn guest_daemon_attaches_detaches_and_returns_to_a_joining_main_thread() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let main_env = jni::install_env(&mut e).unwrap().0;
    let main_native = e.read_u64(main_env + 8).unwrap();
    let data = e.alloc_data(88, 8).unwrap();
    e.write(data, &[0xcc; 88]).unwrap();
    e.write_u64(data, e.jvm).unwrap();

    let child = child_entry(&mut e);
    let create = e.import_stub("pthread_create").unwrap();
    let join = e.import_stub("pthread_join").unwrap();
    for (reg, value) in [(19, data), (20, create), (21, child), (22, join)] {
        e.uc.reg_write(crate::reg_x(reg), value).unwrap();
    }
    let words = [
        0xa9bf_7bfd,
        0x9100_2260,
        0xaa1f_03e1,
        0xaa15_03e2,
        0xaa13_03e3,
        0xd63f_0280,
        0xb900_4660,
        0x3500_00a0, // create(&record, NULL, child, data)
        0xf940_0660,
        0x9101_4261,
        0xd63f_02c0,
        0xb900_4a60, // join(record, &result)
        0x5280_00c0,
        0x72a0_0020,
        0xa8c1_7bfd,
        0xd65f_03c0, // return JNI 1.6
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload_with_budget(
        &Module {
            name: "daemon-attach.so".into(),
            base,
            size: words.len() as u64 * 4,
        },
        QUANTUM * 6,
    )
    .unwrap();

    let word =
        |offset: u64| i32::from_le_bytes(e.read(data + offset, 4).unwrap().try_into().unwrap());
    assert_eq!(word(68), 0, "pthread_create");
    assert_eq!(word(24), 0, "AttachCurrentThreadAsDaemon");
    assert_eq!(word(40), 1, "daemon");
    assert_eq!(word(44), 2, "first child tid");
    assert_eq!(word(28), 0, "DetachCurrentThread");
    assert_eq!(e.read_u64(data + 48).unwrap(), 0, "detached ART TLS slot");
    assert_eq!(word(64), -2, "GetEnv must report JNI_EDETACHED");
    assert_eq!(e.read_u64(data + 56).unwrap(), 0);
    assert_eq!(word(72), 0, "pthread_join");
    assert_eq!(e.read_u64(data + 80).unwrap(), data);

    let record = e.read_u64(data + 8).unwrap();
    let env = e.read_u64(data + 16).unwrap();
    let native = e.read_u64(data + 32).unwrap();
    assert_ne!(env, main_env);
    assert_ne!(native, main_native);
    for pointer in [record, env, native] {
        assert_ne!(pointer, 0);
        assert_ne!(pointer, 0xcccc_cccc_cccc_cccc);
        assert!(matches!(
            e.read(pointer, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    assert_eq!(e.current_tid, e.process_id);
    assert_eq!(e.pthreads.live_count(), 1);
    assert!(!e.scheduler.has_ready());
    assert_eq!(e.jni_state.environments.len(), 1);
    assert_eq!(jni::current_peer(&e).unwrap(), (main, main_native));
}

fn child_entry(e: &mut Engine) -> u64 {
    // Clang-assembled arm64. Each thread holds the shared result block in x19.
    e.words_stub(&[
        0xa9bf_7bf3,
        0xaa00_03f3, // save x19/lr, x19 = arg
        0xf940_0260,
        0x9100_4261,
        0xaa1f_03e2, // vm, &env, NULL
        0xf940_0009,
        0xf940_1d29,
        0xd63f_0120, // VM[7] AttachCurrentThreadAsDaemon
        0xb900_1a60,
        0x3500_0300, // save status and skip peer reads on failure
        0xd53b_d049,
        0xf940_1d2a,
        0xf900_126a, // save TPIDR_EL0 slot 7
        0xb940_114b,
        0xb900_2a6b, // save daemon
        0xb940_0d4b,
        0xb900_2e6b, // save tid
        0xf940_0260,
        0xf940_0009,
        0xf940_1529,
        0xd63f_0120, // VM[5] DetachCurrentThread
        0xb900_1e60, // save detach status
        0xd53b_d049,
        0xf940_1d2a,
        0xf900_1a6a, // save slot 7 after detach
        0xf940_0260,
        0x9100_e261,
        0x5280_00c2,
        0x72a0_0022, // vm, &out, JNI 1.6
        0xf940_0009,
        0xf940_1929,
        0xd63f_0120,
        0xb900_4260, // VM[6] GetEnv, save status
        0xaa13_03e0,
        0xa8c1_7bf3,
        0xd65f_03c0, // return arg
    ])
    .unwrap()
}
