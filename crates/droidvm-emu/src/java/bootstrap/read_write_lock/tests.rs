use super::*;
use crate::{
    java::{constructors, instances, thread_peer_tests::child},
    jni, RegisterARM64,
};
use Returned::{Void, Word};

fn fixture() -> (Engine, u64, u64, u64) {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let ctor = MemberReference {
        owner: format!("L{OWNER};"),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    let id = instances::allocate(&mut e, OWNER, &ctor.owner).unwrap();
    assert!(constructors::invoke(&mut e, &ctor, id).unwrap());
    let sync = reference(&e, id, OWNER, "sync", SYNC).unwrap();
    let mut view = |name: &str, ty: &str| {
        let mut target = MemberReference {
            owner: ctor.owner.clone(),
            name: name.into(),
            descriptor: RETURN_LOCK.into(),
        };
        let Some(Returned::Reference(view)) = invoke(&mut e, &target, id, &[]).unwrap() else {
            panic!()
        };
        target.owner = format!("L{INTERFACE};");
        assert_eq!(
            interface(&mut e, &target, id, &[]).unwrap(),
            Some(Returned::Reference(view))
        );
        target.owner = ctor.owner.clone();
        target.descriptor = format!("()L{ty};");
        assert_eq!(
            invoke(&mut e, &target, id, &[]).unwrap(),
            Some(Returned::Reference(view))
        );
        assert_eq!(reference(&e, view, ty, "sync", SYNC).unwrap(), sync);
        view
    };
    let read = view("readLock", READ);
    let write = view("writeLock", WRITE);
    (e, sync, read, write)
}

fn call(e: &mut Engine, view: u64, name: &str) -> Result<Returned, Error> {
    let target = MemberReference {
        owner: format!("L{LOCK};"),
        name: name.into(),
        descriptor: if name == "tryLock" { "()Z" } else { "()V" }.into(),
    };
    interface(e, &target, view, &[])?.ok_or_else(invalid)
}

#[test]
fn write_downgrade_allows_reentrant_reads_but_not_upgrade() {
    let (mut e, s, r, w) = fixture();
    for (id, name, result, n) in [
        (w, "lock", Void, 1),
        (w, "tryLock", Word(1), 2),
        (r, "lock", Void, 0x10002),
        (w, "unlock", Void, 0x10001),
        (w, "unlock", Void, 0x10000),
        (w, "tryLock", Word(0), 0x10000),
        (r, "tryLock", Word(1), 0x20000),
        (r, "unlock", Void, 0x10000),
        (r, "unlock", Void, 0),
    ] {
        assert_eq!(call(&mut e, id, name).unwrap(), result);
        assert_eq!(state::load(&mut e, s).unwrap(), n);
    }
    for view in [r, w] {
        let Err(Error::UncaughtJavaException { object }) = call(&mut e, view, "unlock") else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalMonitorStateException"
        );
        assert_eq!(state::load(&mut e, s).unwrap(), 0);
    }
}

#[test]
fn another_reader_uses_its_thread_local_counter_and_cannot_unlock_the_first() {
    let (mut e, s, r, w) = fixture();
    call(&mut e, r, "lock").unwrap();
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    assert_eq!(call(&mut e, w, "tryLock").unwrap(), Word(0));
    assert!(matches!(
        call(&mut e, w, "lock"),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    for _ in 0..2 {
        call(&mut e, r, "lock").unwrap();
        call(&mut e, r, "lock").unwrap();
        assert_eq!(state::load(&mut e, s).unwrap(), 0x30000);
        call(&mut e, r, "unlock").unwrap();
        call(&mut e, r, "unlock").unwrap();
        assert!(matches!(
            call(&mut e, r, "unlock"),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(state::load(&mut e, s).unwrap(), 0x10000);
    }
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    call(&mut e, r, "unlock").unwrap();
    assert_eq!(state::load(&mut e, s).unwrap(), 0);
}

#[test]
fn saturated_counter_throws_instead_of_wrapping() {
    let (mut e, s, r, w) = fixture();
    call(&mut e, w, "lock").unwrap();
    call(&mut e, r, "lock").unwrap();
    state::publish(&mut e, s, u32::MAX).unwrap();
    assign(
        &mut e,
        s,
        SYNC,
        "firstReaderHoldCount",
        "I",
        Value::Int(65535),
    )
    .unwrap();
    for view in [w, r] {
        let Err(Error::UncaughtJavaException { object }) = call(&mut e, view, "tryLock") else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&object].class, "java/lang/Error");
        assert_eq!(state::load(&mut e, s).unwrap(), u32::MAX);
    }
}
