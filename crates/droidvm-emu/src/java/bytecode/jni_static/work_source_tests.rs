use super::super::file_jni_tests::{argument, call};
use crate::{
    java::{
        bootstrap::work_source::{self, OWNER},
        thread_peer_tests::child,
        values::Value,
    },
    jni, Engine, RegisterARM64,
};

#[test]
fn sign_extended_tokens_restore_the_low_word_across_jni_forms() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let mut method = |name: &str| {
        let m = work_source::definitions(OWNER)
            .find(|m| m.name == name)
            .unwrap();
        let [n, d] = [m.name, m.descriptor].map(|s| {
            let address = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
            e.write(address, format!("{s}\0").as_bytes()).unwrap();
            address
        });
        let id = call(&mut e, 113, &[class, n, d]);
        assert_ne!(id, 0);
        id
    };
    let [get, set, clear, restore] = ["getUid", "setUid", "clear", "restore"].map(&mut method);
    assert_eq!(
        e.java_methods.classes[OWNER].fields[&("UID_NONE".into(), "I".into())],
        Value::Int(-1)
    );
    for variant in 0..3 {
        assert_eq!(call(&mut e, 129, &[class, get]), u64::from(u32::MAX));
        let words = argument(&mut e, variant, 10034);
        assert_eq!(call(&mut e, 132 + variant, &[class, set, words]), u64::MAX);
        assert_eq!(call(&mut e, 132, &[class, set, 0x8000_0001]), 10034);
        assert_eq!(call(&mut e, 132, &[class, clear]), 0xffff_ffff_8000_0001);
        assert_eq!(work_source::uid(&mut e).unwrap(), -1);
        let words = argument(&mut e, variant, 0x1234_5678_0000_0007);
        call(&mut e, 141 + variant, &[class, restore, words]);
        assert_eq!(call(&mut e, 129, &[class, get]), 7);
        assert_eq!(call(&mut e, 132, &[class, clear]), 7);
    }
}

#[test]
fn attached_threads_create_independent_uid_cells_and_recreate_them_after_remove() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    assert_eq!(work_source::uid(&mut e).unwrap(), -1);
    let Value::Reference(key) = e.java_methods.classes[OWNER].fields
        [&("sWorkSourceUid".into(), "Ljava/lang/ThreadLocal;".into())]
    else {
        panic!()
    };
    let main = e.thread_local_get(key).unwrap();
    crate::java::arrays::put_element(&mut e, main, 0, "[I", &987_i32.to_le_bytes()).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    assert!(work_source::uid(&mut e).is_err());
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(work_source::uid(&mut e).unwrap(), -1);
    assert_ne!(e.thread_local_get(key).unwrap(), main);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(work_source::uid(&mut e).unwrap(), 987);
    assert_eq!(e.thread_local_get(key).unwrap(), main);
    e.thread_local_remove(key).unwrap();
    assert_eq!(work_source::uid(&mut e).unwrap(), -1);
    assert_ne!(e.thread_local_get(key).unwrap(), main);
}
