use super::*;
use crate::java::{constructors::assign, monitor, thread_peer, values::Value};

fn attach(e: &mut Engine, group: u64) -> u64 {
    let native = e.alloc_data(64, 8).unwrap();
    thread_peer::create(e, native, group, None, 5, false).unwrap()
}

fn reserved() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let group = main_group(&mut e).unwrap();
    // Reuse a fully constructed peer to test group accounting in isolation.
    let child = attach(&mut e, group);
    remove_attached(&mut e, group, child).unwrap();
    reserve_child(&mut e, group).unwrap();
    (e, group, child)
}

fn verify(e: &mut Engine, group: u64, members: &[u64], reserved: i32) {
    assert!(monitor::unlocked(e, group).unwrap());
    assert_eq!(count(e, group, UNSTARTED).unwrap(), reserved);
    assert_eq!(
        count(e, group, "nthreads").unwrap() as usize,
        members.len() + 1
    );
    let Operand::Reference(array) =
        fields::read_instance(e, OWNER, &field("threads", THREADS), 2, group).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        arrays::get_reference(e, array, 0).unwrap(),
        crate::jni::main_peer(e).unwrap()
    );
    for (i, peer) in members.iter().enumerate() {
        assert_eq!(
            arrays::get_reference(e, array, i as i32 + 1).unwrap(),
            *peer
        );
    }
    assert_eq!(
        arrays::get_reference(e, array, members.len() as i32 + 1).unwrap(),
        0
    );
}

#[test]
fn failed_start_restores_only_the_failed_reservation_and_allows_retry() {
    let (mut e, group, child) = reserved();
    add_child(&mut e, group, child).unwrap();
    verify(&mut e, group, &[child], 0);
    let later = attach(&mut e, group);
    reserve_child(&mut e, group).unwrap();
    thread_start_failed(&mut e, group, child).unwrap();
    verify(&mut e, group, &[later], 2);
    add_child(&mut e, group, child).unwrap();
    verify(&mut e, group, &[later, child], 1);
    remove_attached(&mut e, group, child).unwrap();
    verify(&mut e, group, &[later], 1);
}

#[test]
fn destroyed_group_rejects_start_without_consuming_the_reservation() {
    let (mut e, group, child) = reserved();
    assign(&mut e, group, OWNER, "destroyed", "Z", Value::Boolean(true)).unwrap();
    let Err(Error::UncaughtJavaException { object }) = add_child(&mut e, group, child) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalThreadStateException"
    );
    assert_eq!(crate::jni::pending(&e), None);
    verify(&mut e, group, &[], 1);
}
