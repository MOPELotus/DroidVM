//! Android 16 arm64 ART peer identity across JNI and bionic TLS.
use super::{install_env, install_jvm, is_attached, jvm_call};
use crate::{jni, tls, Engine, Error, Module, RegisterARM64};

fn peer(e: &Engine, env: u64, vm: u64) -> u64 {
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
    let thread = e.read_u64(tp + 56).unwrap();
    assert_ne!(thread, 0);
    assert_ne!(thread, tls::current_thread(e).unwrap());
    assert_ne!(thread, env);
    assert_ne!(e.read_u64(env).unwrap(), 0);
    assert_eq!(e.read_u64(env + 8).unwrap(), thread);
    assert_eq!(e.read_u64(env + 16).unwrap(), vm);
    assert_eq!(e.read(thread + 12, 4).unwrap(), e.current_tid.to_le_bytes());
    assert_eq!(e.read(thread + 16, 4).unwrap(), [0; 4]);
    thread
}

fn detach(e: &mut Engine, vm: u64) -> Result<u64, Error> {
    e.set_ret(vm)?;
    jvm_call(e, 5)?;
    e.reg(0)
}

#[test]
fn managed_peers_share_the_vm_and_table_but_have_distinct_tls_identities() {
    let mut e = Engine::new().unwrap();
    let main_tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
    let vm = install_jvm(&mut e).unwrap().0;
    assert_eq!(e.read_u64(main_tp + 56).unwrap(), 0);
    let main = install_env(&mut e).unwrap().0;
    let main_peer = peer(&e, main, vm);
    let (_, child_tp) = tls::install_test_context(&mut e, 2);
    assert_eq!(e.read_u64(child_tp + 56).unwrap(), 0);
    let child = install_env(&mut e).unwrap().0;
    let child_peer = peer(&e, child, vm);
    assert_ne!(child_peer, main_peer);
    assert_ne!(child, main);
    assert_eq!(e.read_u64(child).unwrap(), e.read_u64(main).unwrap());
    assert_eq!(install_env(&mut e).unwrap().0, child);
    assert_eq!(peer(&e, child, vm), child_peer);
    assert_eq!(detach(&mut e, vm).unwrap(), 0);
    assert!(!is_attached(&e));
    assert_eq!(e.read_u64(child_tp + 56).unwrap(), 0);
    assert_eq!(e.read_u64(main_tp + 56).unwrap(), main_peer);

    e.current_tid = e.process_id;
    e.uc.reg_write(RegisterARM64::TPIDR_EL0, main_tp).unwrap();
    assert_eq!(install_env(&mut e).unwrap().0, main);
    assert_eq!(peer(&e, main, vm), main_peer);
}

#[test]
fn pending_exception_blocks_detach_without_clearing_the_peer() {
    let mut e = Engine::new().unwrap();
    let vm = install_jvm(&mut e).unwrap().0;
    let (_, tp) = tls::install_test_context(&mut e, 2);
    let env = install_env(&mut e).unwrap().0;
    let before = peer(&e, env, vm);
    let class = e.intern_class("java/lang/NoSuchMethodError").unwrap();
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::call(&mut e, 14).unwrap();
    let exception = jni::pending(&e).unwrap();
    assert!(matches!(detach(&mut e, vm), Err(Error::JniContext(_))));
    assert_eq!(jni::pending(&e), Some(exception));
    assert!(is_attached(&e));
    assert_eq!(peer(&e, env, vm), before);
    e.set_ret(env).unwrap();
    jni::call(&mut e, 17).unwrap();
    assert_eq!(detach(&mut e, vm).unwrap(), 0);
    assert_eq!(e.read_u64(tp + 56).unwrap(), 0);
}

#[test]
fn arm64_get_env_and_mrs_observe_the_same_native_thread() {
    let mut e = Engine::new().unwrap();
    let vm = install_jvm(&mut e).unwrap().0;
    let env = install_env(&mut e).unwrap().0;
    let thread = peer(&e, env, vm);
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
    let words = [
        0xa9be_7bfd,
        0x9100_43e1, // save fp/lr and pass sp+16 as the output
        0x5280_00c2,
        0x72a0_0022, // w2 = JNI_VERSION_1_6
        0xf940_0009,
        0xf940_1929,
        0xd63f_0120, // vm->GetEnv(vm, &env, version)
        0x2a00_03fa,
        0xf940_0bf3, // w26 = status, x19 = env
        0xd53b_d054,
        0xf940_1e95, // mrs x20,tpidr_el0; ldr x21,[x20,#56]
        0xf940_0676,
        0xf940_0a77, // x22 = env->self, x23 = env->vm
        0xb940_0eb8,
        0xb940_12b9, // w24 = tid, w25 = daemon
        0x5280_00c0,
        0x72a0_0020,
        0xa8c2_7bfd,
        0xd65f_03c0, // return JNI 1.6
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "art-peer.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    for (reg, expected) in [
        (26, 0),
        (19, env),
        (20, tp),
        (21, thread),
        (22, thread),
        (23, vm),
        (24, u64::from(e.current_tid)),
        (25, 0),
    ] {
        assert_eq!(e.reg(reg).unwrap(), expected, "x{reg}");
    }
}

#[test]
fn native_state_thin_lock_ids_guards_and_expired_addresses() {
    let mut e = Engine::new().unwrap();
    let vm = install_jvm(&mut e).unwrap().0;
    let main = install_env(&mut e).unwrap().0;
    let thread = peer(&e, main, vm);
    assert_eq!(e.read_u64(thread).unwrap(), 0x5c00_0000);
    assert_eq!(e.read(thread + 8, 4).unwrap(), 1u32.to_le_bytes());
    assert!(e.read(thread + 24, 1).is_err());
    assert!(e.read(main + 24, 1).is_err());
    tls::install_test_context(&mut e, 71);
    let child = install_env(&mut e).unwrap().0;
    let old = peer(&e, child, vm);
    assert_eq!(e.read(old + 8, 4).unwrap(), 2u32.to_le_bytes());
    detach(&mut e, vm).unwrap();
    assert!(e.read_u64(child).is_err());
    assert!(e.read_u64(old).is_err());
    let new = install_env(&mut e).unwrap().0;
    let current = peer(&e, new, vm);
    assert_ne!(old, current);
    assert_ne!(child, new);
    assert_eq!(e.read(current + 8, 4).unwrap(), 2u32.to_le_bytes());
}

#[test]
fn occupied_slot_and_failed_detach_preserve_the_current_owner() {
    let mut e = Engine::new().unwrap();
    let vm = install_jvm(&mut e).unwrap().0;
    let (_, tp) = tls::install_test_context(&mut e, 71);
    let slot = tp + 56;
    e.write_u64(slot, 1234).unwrap();
    assert!(install_env(&mut e).is_err());
    assert!(!is_attached(&e));
    assert_eq!(e.read_u64(slot).unwrap(), 1234);
    e.write_u64(slot, 0).unwrap();
    let env = install_env(&mut e).unwrap().0;
    let thread = peer(&e, env, vm);
    let object = e.new_string("local").unwrap();
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::call(&mut e, 25).unwrap();
    let local = e.reg(0).unwrap();
    e.write_u64(slot, 1234).unwrap();
    assert!(detach(&mut e, vm).is_err());
    assert_eq!(e.read_u64(slot).unwrap(), 1234);
    assert_eq!(jni::resolve_reference(&e, local).unwrap(), object);
    e.write_u64(slot, thread).unwrap();
    assert_eq!(install_env(&mut e).unwrap().0, env);
    assert_eq!(detach(&mut e, vm).unwrap(), 0);
    assert!(jni::resolve_reference(&e, local).is_err());
}

#[test]
fn failed_attach_preserves_the_last_peer_address_but_detach_never_recycles_it() {
    use super::peer::MAX_PEERS;

    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let vm = e.jvm;
    let record = e.alloc_data(8, 8).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    e.import_stub("pthread_create").unwrap();
    for (index, value) in [record, 0, 0x4000, 0].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
    }
    e.dispatch_host_import("pthread_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    crate::pthread::start(&mut e).unwrap();
    let slot = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    let attach = |e: &mut Engine| -> Result<u64, Error> {
        e.set_ret(vm)?;
        e.uc.reg_write(RegisterARM64::X1, out)?;
        e.uc.reg_write(RegisterARM64::X2, 0)?;
        jvm_call(e, 4)?;
        e.reg(0)
    };

    e.jni_state.next_peer = MAX_PEERS - 1;
    let saved = e.objects.next;
    e.objects.next = crate::DATA_ARENA + crate::ARENA_LIMIT;
    e.write(out, &[0xa5; 8]).unwrap();
    assert!(matches!(attach(&mut e), Err(Error::Allocation(_))));
    assert_eq!(e.jni_state.next_peer, MAX_PEERS - 1);
    assert!(!is_attached(&e));
    assert_eq!(e.read_u64(slot).unwrap(), 0);
    assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);

    e.objects.next = saved;
    assert_eq!(attach(&mut e).unwrap(), 0);
    assert_eq!(e.jni_state.next_peer, MAX_PEERS);
    let env = e.read_u64(out).unwrap();
    let native = peer(&e, env, vm);
    assert_eq!(jni::current_peer(&e).unwrap().1, native);
    assert_eq!(detach(&mut e, vm).unwrap(), 0);
    assert_eq!(e.jni_state.next_peer, MAX_PEERS);
    assert_eq!(e.read_u64(slot).unwrap(), 0);
    assert!(e.read_u64(env).is_err());
    assert!(e.read_u64(native).is_err());

    e.write(out, &[0xa5; 8]).unwrap();
    let cursor = e.objects.next;
    assert!(matches!(
        attach(&mut e),
        Err(Error::Allocation(reason)) if reason.contains("address window exhausted")
    ));
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.jni_state.next_peer, MAX_PEERS);
    assert!(!is_attached(&e));
    assert_eq!(e.read_u64(slot).unwrap(), 0);
    assert_eq!(e.read(out, 8).unwrap(), [0xa5; 8]);
    assert_eq!(jni::main_peer(&e), Some(main));
}
