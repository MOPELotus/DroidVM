//! Android 16 libcore `Thread.currentThread()` through the guest JNI table.
use crate::{jni, tls, Engine, Error, RegisterARM64};

const OWNER: &str = "java/lang/Thread";
const SIGNATURE: &str = "()Ljava/lang/Thread;";

fn call(e: &mut Engine, env: u64, slot: u32, class: u64, id: u64, arg: u64) -> Result<u64, Error> {
    e.set_ret(env)?;
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.uc.reg_write(RegisterARM64::X3, arg)?;
    jni::guest_call(e, slot)?;
    e.reg(0)
}

fn lookup(e: &mut Engine, env: u64, slot: u32, class: u64, signature: &str) -> Result<u64, Error> {
    let name = b"currentThread\0";
    let text = e.alloc_data((name.len() + signature.len() + 1) as u64, 8)?;
    e.write(text, name)?;
    let descriptor = text + name.len() as u64;
    e.write(descriptor, format!("{signature}\0").as_bytes())?;
    call(e, env, slot, class, text, descriptor)
}

#[test]
fn current_thread_is_static_and_returns_the_same_main_peer_in_all_object_slots() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let class = e.intern_class(OWNER).unwrap();
    let method = lookup(&mut e, env, 113, class, SIGNATURE).unwrap();
    assert_ne!(method, 0);
    assert_eq!(lookup(&mut e, env, 113, class, SIGNATURE).unwrap(), method);
    let ids = e.java_methods.ids.len();
    assert!(lookup(&mut e, env, 33, class, SIGNATURE).is_err());
    assert!(lookup(&mut e, env, 113, class, "()Ljava/lang/Object;").is_err());
    assert_eq!(e.java_methods.ids.len(), ids);
    let other = e.intern_class("java/lang/ThreadGroup").unwrap();
    for (slot, receiver, id) in [
        (34, main, method),
        (114, other, method),
        (114, class, 0),
        (129, class, method),
        (143, class, method),
    ] {
        assert!(call(&mut e, env, slot, receiver, id, 0).is_err());
    }
    for slot in 114..=116 {
        let handle = call(&mut e, env, slot, class, method, 0).unwrap();
        assert_eq!(jni::resolve_reference(&e, handle).unwrap(), main);
        assert_eq!(call(&mut e, env, 232, handle, 0, 0).unwrap(), 1);
    }
    assert_eq!(e.java_instances.values[&main].class, OWNER);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn secondary_environment_without_java_peer_cannot_borrow_the_main_thread() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let class = e.intern_class(OWNER).unwrap();
    let method = lookup(&mut e, env, 113, class, SIGNATURE).unwrap();
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
    tls::install_test_context(&mut e, 2);
    let child = jni::install_env(&mut e).unwrap().0;
    assert_ne!(env, child);
    assert!(matches!(
        call(&mut e, env, 114, class, method, 0),
        Err(Error::JniContext(_))
    ));
    assert_eq!(
        lookup(&mut e, child, 113, class, SIGNATURE).unwrap(),
        method
    );
    let before = e.objects.next;
    for slot in 114..=116 {
        assert!(matches!(
            call(&mut e, child, slot, class, method, 0),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
    assert_eq!(e.objects.next, before);
    assert_eq!(jni::pending(&e), None);
    e.current_tid = e.process_id;
    e.uc.reg_write(RegisterARM64::TPIDR_EL0, tp).unwrap();
    let handle = call(&mut e, env, 114, class, method, 0).unwrap();
    assert_eq!(jni::resolve_reference(&e, handle).unwrap(), main);
}

#[test]
fn current_thread_rejects_a_java_object_with_a_mismatched_native_peer() {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let class = e.intern_class(OWNER).unwrap();
    let method = lookup(&mut e, env, 113, class, SIGNATURE).unwrap();
    let key = (OWNER.into(), "nativePeer".into(), "J".into());
    *e.java_instances
        .values
        .get_mut(&main)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = super::values::Value::Long(0);
    assert!(matches!(
        call(&mut e, env, 114, class, method, 0),
        Err(Error::InvalidJavaObject(_))
    ));
}
