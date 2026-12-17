//! Android 16 ThreadLocal.java:161–265,386–394,482–534,623–661,705–744.
use super::*;
use crate::{java::thread_peer_tests::child, jni, RegisterARM64};

fn locals(e: &Engine, peer: u64) -> u64 {
    reference(e, peer, THREAD, "threadLocals", MAP_T).unwrap()
}

fn table(e: &Engine, map: u64) -> u64 {
    reference(e, map, MAP, "table", TABLE).unwrap()
}

#[test]
fn same_key_tracks_attached_java_peers_across_scheduler_rotations() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let key = e.new_thread_local().unwrap();
    e.thread_local_set(key, main).unwrap();
    let lookup = e.new_resource_lookup_local().unwrap();
    let original = e.thread_local_get(lookup).unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    assert!(e.thread_local_get(key).is_err());
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let worker = jni::current_peer(&e).unwrap().0;
    assert_ne!(worker, main);
    assert_eq!(e.thread_local_get(key).unwrap(), 0);
    assert_ne!(locals(&e, worker), locals(&e, main));
    let other = e.thread_local_get(lookup).unwrap();
    assert_ne!(original, other);
    e.thread_local_set(key, worker).unwrap();
    for peer in [main, worker, main] {
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(jni::current_peer(&e).unwrap().0, peer);
        assert_eq!(e.thread_local_get(key).unwrap(), peer);
        assert_eq!(
            e.thread_local_get(lookup).unwrap(),
            if peer == main { original } else { other }
        );
    }
}

#[test]
fn null_value_retains_entry_until_remove_and_get_recreates_it() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let key = e.new_thread_local().unwrap();
    e.thread_local_remove(key).unwrap();
    assert_eq!(locals(&e, main), 0);
    assert_eq!(e.thread_local_get(key).unwrap(), 0);
    let map = locals(&e, main);
    let array = table(&e, map);
    let index = number(&e, key, LOCAL, "threadLocalHashCode").unwrap() & 15;
    let entry = arrays::get_reference(&e, array, index).unwrap();
    assert_ne!(entry, 0);
    e.thread_local_set(key, main).unwrap();
    e.thread_local_set(key, 0).unwrap();
    assert_eq!(arrays::get_reference(&e, array, index).unwrap(), entry);
    assert_eq!(e.thread_local_get(key).unwrap(), 0);
    assert_eq!(number(&e, map, MAP, "size").unwrap(), 1);
    e.thread_local_set(key, main).unwrap();
    e.thread_local_remove(key).unwrap();
    assert_eq!(reference(&e, entry, REF, "referent", OBJECT).unwrap(), 0);
    assert_eq!(reference(&e, entry, ENTRY, "value", OBJECT).unwrap(), 0);
    assert_eq!(arrays::get_reference(&e, array, index).unwrap(), 0);
    assert_eq!(number(&e, map, MAP, "size").unwrap(), 0);
    assert_eq!(e.thread_local_get(key).unwrap(), 0);
    let fresh = arrays::get_reference(&e, array, index).unwrap();
    assert_ne!(fresh, 0);
    assert_ne!(fresh, entry);
}

#[test]
fn deleting_head_of_wrapped_collision_run_relocates_survivors() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let mut keys = vec![];
    for _ in 0..48 {
        let key = e.new_thread_local().unwrap();
        if number(&e, key, LOCAL, "threadLocalHashCode").unwrap() & 15 == 15 {
            e.thread_local_set(key, key).unwrap();
            keys.push(key);
        }
    }
    assert_eq!(keys.len(), 3);
    let map = locals(&e, main);
    let array = table(&e, map);
    let second = arrays::get_reference(&e, array, 0).unwrap();
    let third = arrays::get_reference(&e, array, 1).unwrap();
    e.thread_local_remove(keys[0]).unwrap();
    assert_eq!(number(&e, map, MAP, "size").unwrap(), 2);
    assert_eq!(arrays::get_reference(&e, array, 15).unwrap(), second);
    assert_eq!(arrays::get_reference(&e, array, 0).unwrap(), third);
    assert_eq!(arrays::get_reference(&e, array, 1).unwrap(), 0);
    for &key in &keys[1..] {
        assert_eq!(e.thread_local_get(key).unwrap(), key);
    }
}

#[test]
fn tenth_live_entry_doubles_table_and_recomputes_threshold() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let mut keys = vec![];
    for i in 1..=10 {
        let key = e.new_thread_local().unwrap();
        e.thread_local_set(key, key).unwrap();
        keys.push(key);
        let map = locals(&e, main);
        let (capacity, threshold) = if i < 10 { (16, 10) } else { (32, 21) };
        assert_eq!(number(&e, map, MAP, "size").unwrap(), i);
        assert_eq!(number(&e, map, MAP, "threshold").unwrap(), threshold);
        assert_eq!(arrays::length(&e, table(&e, map)).unwrap(), capacity);
    }
    for key in keys {
        assert_eq!(e.thread_local_get(key).unwrap(), key);
    }
}
