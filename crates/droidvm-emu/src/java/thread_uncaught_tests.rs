//! Android 16 `Thread.dispatchUncaughtException` and `ThreadGroup.uncaughtException`.
use super::{arrays, monitor_tests::attach_child, thread_group, values::Value};
use crate::{jni, stdio::captured_stderr, Engine, RegisterARM64};

const NAME: &str = "org.example.uncaught-worker";
const GROUP: &str = "Ljava/lang/ThreadGroup;";

fn reference(e: &Engine, object: u64, name: &str, descriptor: &str) -> u64 {
    let instance = &e.java_instances.values[&object];
    let key = (instance.class.clone(), name.into(), descriptor.into());
    let Value::Reference(id) = instance.fields[&key] else {
        panic!("missing reference {name}");
    };
    assert_ne!(id, 0);
    id
}

fn set_handler(e: &mut Engine, peer: u64, handler: u64) {
    let key = (
        "java/lang/Thread".into(),
        "uncaughtExceptionHandler".into(),
        "Ljava/lang/Thread$UncaughtExceptionHandler;".into(),
    );
    *e.java_instances
        .values
        .get_mut(&peer)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Reference(handler);
}

fn detach(e: &mut Engine) -> Result<u64, crate::Error> {
    e.set_ret(e.jvm)?;
    jni::jvm_call(e, 5)?;
    e.reg(0)
}

fn run_detach(custom_handler: bool, closed: bool) {
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let group = thread_group::main_group(&mut e).unwrap();
    let members = reference(&e, group, "threads", "[Ljava/lang/Thread;");
    let name = e.alloc_data(NAME.len() as u64 + 1, 8).unwrap();
    e.write(name, format!("{NAME}\0").as_bytes()).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    e.write_u32(args, 0x10006).unwrap();
    e.write_u64(args + 8, name).unwrap();
    e.write_u64(args + 16, 0).unwrap();
    let env = attach_child(&mut e, args);
    let (peer, native) = jni::current_peer(&e).unwrap();
    let tls = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap() + 56;
    assert_ne!(
        e.thread_names.bytes(e.current_tid).unwrap(),
        NAME.as_bytes()
    );
    assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), peer);
    let lock = reference(&e, peer, "lock", "Ljava/lang/Object;");
    let word = (
        "java/lang/Object".into(),
        "shadow$_monitor_".into(),
        "I".into(),
    );
    let count = (
        "java/lang/ThreadGroup".into(),
        "nthreads".into(),
        "I".into(),
    );
    let native_peer = ("java/lang/Thread".into(), "nativePeer".into(), "J".into());
    for _ in 0..2 {
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, lock).unwrap();
        jni::guest_call(&mut e, 217).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
    }
    let held = e.java_instances.values[&lock].fields[&word].clone();
    assert_ne!(held, Value::Int(0));
    if custom_handler {
        // The system group implements the handler interface and differs from the child's group.
        let system = reference(&e, group, "parent", GROUP);
        set_handler(&mut e, peer, system);
    }

    let class = e.intern_class("java/lang/InterruptedException").unwrap();
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::guest_call(&mut e, 14).unwrap(); // ThrowNew with a null message
    assert_eq!(e.reg(0).unwrap(), 0);
    let pending = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&pending].class,
        "java/lang/InterruptedException"
    );
    assert!(captured_stderr(&e).is_empty());

    let saved = closed.then(|| {
        let fd = e.descriptors.duplicate(2).unwrap().unwrap();
        assert!(e.descriptors.close(2));
        fd
    });
    if custom_handler || closed {
        assert!(matches!(
            detach(&mut e),
            Err(crate::Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(jni::pending(&e), Some(pending));
        assert_eq!(jni::current_peer(&e).unwrap(), (peer, native));
        assert_eq!(e.read_u64(tls).unwrap(), native);
        assert_eq!(e.java_instances.values[&lock].fields[&word], held);
        assert_eq!(
            e.java_instances.values[&group].fields[&count],
            Value::Int(2)
        );
        assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), peer);
        assert!(captured_stderr(&e).is_empty());
        set_handler(&mut e, peer, 0);
        if let Some(fd) = saved {
            assert_eq!(e.descriptors.duplicate_to(fd, 2, false), Ok(Some(2)));
            assert!(e.descriptors.close(fd));
        }
    }

    assert_eq!(detach(&mut e).unwrap(), 0);
    assert!(!jni::is_attached(&e));
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.read_u64(tls).unwrap(), 0);
    assert!(e.read_u64(env).is_err());
    assert_eq!(
        e.java_instances.values[&peer].fields[&native_peer],
        Value::Long(0)
    );
    assert_eq!(e.java_instances.values[&lock].fields[&word], Value::Int(0));
    assert_eq!(
        e.java_instances.values[&group].fields[&count],
        Value::Int(1)
    );
    assert_eq!(arrays::get_reference(&e, members, 0).unwrap(), main);
    assert_eq!(arrays::get_reference(&e, members, 1).unwrap(), 0);
    assert_eq!(
        captured_stderr(&e),
        format!("Exception in thread \"{NAME}\" java.lang.InterruptedException\n").as_bytes()
    );
}

#[test]
fn detach_reports_uncaught_exception_with_full_java_name_and_cleans_up() {
    run_detach(false, false);
}

#[test]
fn explicit_handler_preserves_pending_peer_and_locks_until_retry() {
    run_detach(true, false);
}

#[test]
fn closed_stderr_restores_original_exception_until_retry() {
    run_detach(false, true);
}
