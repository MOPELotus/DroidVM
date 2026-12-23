mod dispatch;
use super::*;
use crate::java::{
    classes::RuntimeClass,
    instances::{self, Construction},
    values::Value,
};
use crate::{jni, Engine, QueueBuild};
use droidvm_apk::dex::{Class, MemberReference};

const OWNER: &str = "android/os/Handler";
const HANDLER: &str = "Landroid/os/Handler;";
const LOOPER: &str = "Landroid/os/Looper;";
const SIGNATURE: &str = "(Landroid/os/Looper;)V";

fn fixture() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    let looper = e.prepare_main_looper().unwrap();
    (e, looper)
}

#[test]
fn static_looper_lookups_return_prepared_receiver_without_jni_ids() {
    let (mut e, looper) = fixture();
    for name in ["getMainLooper", "myLooper"] {
        let source = bootstrap_method_source(LOOPER, name, LOOPER, "L");
        for opcode in [0x0071, 0x0077] {
            let m = method(1, &[opcode, 0, 0, 0x000c, 0x0e]);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.run_with_engine(Some(&mut e)).unwrap();
            assert!(matches!(f.get(0).unwrap(), Register::Reference(id) if id == looper));
        }
    }
    assert!(e.java_methods.ids.is_empty());
}

fn check(e: &Engine, handler: u64, looper: u64) {
    let obj = &e.java_instances.values[&handler];
    assert_eq!(obj.construction, Construction::Complete);
    for name in ["java/lang/Object", OWNER] {
        assert!(obj.constructed_owners.contains(name));
    }
    let get = |name: &str, ty: &str| &obj.fields[&(OWNER.into(), name.into(), ty.into())];
    let queue = "Landroid/os/MessageQueue;";
    assert_eq!(get("mLooper", LOOPER), &Value::Reference(looper));
    assert_eq!(
        get("mQueue", queue),
        &e.java_instances.values[&looper].fields
            [&("android/os/Looper".into(), "mQueue".into(), queue.into())]
    );
    assert_eq!(
        get("mCallback", "Landroid/os/Handler$Callback;"),
        &Value::Reference(0)
    );
    for name in ["mAsynchronous", "mIsShared"] {
        assert_eq!(get(name, "Z"), &Value::Boolean(false));
    }
}

#[test]
fn explicit_handler_direct_forms_and_null_looper() {
    let (mut e, looper) = fixture();
    let source = bootstrap_method_source(HANDLER, "<init>", "V", "VL");
    for (invoke, registers) in [(0x2070, 0x10), (0x0276, 0)] {
        let mut m = ordinary(
            "(Landroid/os/Looper;)Landroid/os/Handler;",
            2,
            1,
            &[0x0022, 0, invoke, 0, registers, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 2;
        let run = |e: &mut Engine, arg| execute_static(OWNER, &m, Some(&source), &[arg], Some(e));
        let Returned::Reference(handler) = run(&mut e, Register::Reference(looper)).unwrap() else {
            panic!()
        };
        check(&e, handler, looper);
        let Err(Error::UncaughtJavaException { object }) = run(&mut e, Register::Word(0)) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
    }
}

fn handler_child() -> (Engine, u64) {
    let (mut e, looper) = fixture();
    let mut ctor = ordinary(SIGNATURE, 2, 2, &[0x2070, 0, 0x10, 0x000e]);
    ctor.name = "<init>".into();
    ctor.access_flags = 0x10001;
    ctor.code.as_mut().unwrap().outgoing = 2;
    let owner = "test/HandlerChild";
    let mut handle = ordinary("(Landroid/os/Message;)V", 2, 2, &[0x000e]);
    handle.name = "handleMessage".into();
    handle.access_flags = 1;
    let ty = format!("L{owner};");
    let mut class = RuntimeClass::new(Class {
        name: ty.clone(),
        parent: Some(HANDLER.into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![ctor, handle],
    })
    .unwrap();
    class.source = Some(Arc::new(bootstrap_method_source(
        HANDLER, "<init>", "V", "VL",
    )));
    e.java_methods.classes.insert(owner.into(), class);
    let id = instances::allocate(&mut e, owner, &ty).unwrap();
    let target = MemberReference {
        owner: ty,
        name: "<init>".into(),
        descriptor: SIGNATURE.into(),
    };
    let frame = managed_constructor::prepare(
        &mut e,
        None,
        &target,
        &[Register::Reference(id), Register::Reference(looper)],
    )
    .unwrap()
    .unwrap();
    assert_eq!(execute_entry(frame, Some(&mut e)).unwrap(), Returned::Void);
    check(&e, id, looper);
    assert!(e.java_instances.values[&id]
        .constructed_owners
        .contains(owner));
    (e, id)
}

#[test]
fn dex_handler_child_dispatches_override_and_super_on_the_same_receiver() {
    use crate::java::linking::Dispatch;
    let (mut e, id) = handler_child();
    let target = MemberReference {
        owner: HANDLER.into(),
        name: "handleMessage".into(),
        descriptor: "(Landroid/os/Message;)V".into(),
    };
    let call = |e: &mut Engine, msg, dispatch| {
        native_virtual::handler_frame(
            e,
            "test/HandlerChild",
            &target,
            &[Register::Reference(id), msg],
            dispatch,
        )
    };
    assert!(call(&mut e, Register::Reference(id), Dispatch::Virtual).is_err());
    let frame = call(&mut e, Register::Word(0), Dispatch::Virtual)
        .unwrap()
        .unwrap();
    assert_eq!(frame.class, "test/HandlerChild");
    assert_eq!(execute_entry(frame, Some(&mut e)).unwrap(), Returned::Void);
    assert!(call(&mut e, Register::Word(0), Dispatch::Super)
        .unwrap()
        .is_none());
}

fn implicit(e: &mut Engine, invoke: u16) -> Result<u64, Error> {
    let source = bootstrap_method_source(HANDLER, "<init>", "V", "V");
    let mut m = ordinary(
        "()Landroid/os/Handler;",
        1,
        0,
        &[0x0022, 0, invoke, 0, 0, 0x0011],
    );
    m.code.as_mut().unwrap().outgoing = 1;
    let Returned::Reference(id) = execute_static(OWNER, &m, Some(&source), &[], Some(e))? else {
        panic!()
    };
    Ok(id)
}

#[test]
fn no_argument_handler_binds_the_calling_loop_in_both_direct_forms() {
    let (mut e, looper) = fixture();
    let a = implicit(&mut e, 0x1070).unwrap();
    let b = implicit(&mut e, 0x0176).unwrap();
    assert_ne!(a, b);
    check(&e, a, looper);
    check(&e, b, looper);
}

#[test]
fn worker_handlers_use_the_main_queue_only_when_explicitly_supplied() {
    use crate::{
        java::{constructors::throwable, thread_peer_tests::child},
        RegisterARM64,
    };
    let (mut e, main) = fixture();
    e.pthreads.main_nice = 13;
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(e.my_looper().unwrap(), 0);
    let Err(Error::UncaughtJavaException { object }) = implicit(&mut e, 0x1070) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/RuntimeException"
    );
    let message = throwable::message(&mut e, object).unwrap();
    assert_eq!(String::from_utf16(&crate::strings::contents(&e,message).unwrap()).unwrap(),"Can't create handler inside thread Thread[Thread-0,3,main] that has not called Looper.prepare()");
    let with_callback = |e: &mut Engine, callback| -> Result<u64, Error> {
        let id = instances::allocate(e, "Caller", HANDLER)?;
        let target = MemberReference {
            owner: HANDLER.into(),
            name: "<init>".into(),
            descriptor: "(Landroid/os/Handler$Callback;)V".into(),
        };
        assert!(crate::java::constructors::invoke_argument(
            e,
            &target,
            id,
            Some(Value::Reference(callback))
        )?);
        Ok(id)
    };
    let Err(Error::UncaughtJavaException { object }) = with_callback(&mut e, 0) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/RuntimeException"
    );
    assert_eq!(e.main_looper().unwrap(), main);
    check_explicit_queue(&mut e, main);
    let local = e.prepare_looper().unwrap();
    assert_ne!(local, main);
    let id = implicit(&mut e, 0x1070).unwrap();
    check(&e, id, local);
    let handler = with_callback(&mut e, 0).unwrap();
    check_explicit_queue(&mut e, main);
    check(&e, handler, local);
    assert!(matches!(
        with_callback(&mut e, local),
        Err(Error::InvalidJavaObject(_))
    ));
}

fn check_explicit_queue(e: &mut Engine, main: u64) {
    use crate::java::{bootstrap::handler::PAIR, bytecode::jni_new::bootstrap_arguments};
    let target = MemberReference {
        owner: HANDLER.into(),
        name: "<init>".into(),
        descriptor: PAIR.into(),
    };
    let looper = Register::Reference(main);
    assert!(bootstrap_arguments(e, PAIR, &[looper, looper]).is_err());
    let args = bootstrap_arguments(e, PAIR, &[looper, Register::Word(0)]).unwrap();
    let id = instances::allocate(e, "Caller", HANDLER).unwrap();
    assert!(crate::java::constructors::invoke_argument(e, &target, id, args).unwrap());
    check(e, id, main);
}

#[test]
fn looper_get_thread_reads_the_preparing_peer_across_attached_threads() {
    use crate::{
        java::{thread_current, thread_peer_tests::child},
        RegisterARM64,
    };
    let (mut e, main) = fixture();
    let creator = thread_current::current(&e).unwrap();
    let source = bootstrap_method_source(LOOPER, "getThread", "Ljava/lang/Thread;", "L");
    let run = |e: &mut Engine, looper: u64, invoke| {
        let mut m = ordinary(
            "(Landroid/os/Looper;)Ljava/lang/Thread;",
            1,
            1,
            &[invoke, 0, 0, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        let Returned::Reference(id) = execute_static(
            OWNER,
            &m,
            Some(&source),
            &[Register::Reference(looper)],
            Some(e),
        )
        .unwrap() else {
            panic!()
        };
        id
    };
    assert_eq!(run(&mut e, main, 0x106e), creator);
    let out = e.alloc_data(8, 8).unwrap();
    child(&mut e);
    e.set_ret(e.jvm).unwrap();
    e.uc.reg_write(RegisterARM64::X1, out).unwrap();
    e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
    jni::jvm_call(&mut e, 4).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let worker = thread_current::current(&e).unwrap();
    assert_ne!(creator, worker);
    assert_eq!(run(&mut e, main, 0x0174), creator);
    assert_eq!(e.my_looper().unwrap(), 0);
    let local = e.prepare_looper().unwrap();
    assert_eq!(run(&mut e, local, 0x106e), worker);
}
