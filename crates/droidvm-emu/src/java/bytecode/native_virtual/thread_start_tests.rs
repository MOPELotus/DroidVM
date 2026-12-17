use crate::java::{
    bytecode::{
        execute_static,
        tests::{bootstrap_method_source, ordinary},
        Register, Returned,
    },
    classes::RuntimeClass,
    constructors::assign,
    instances::{self, Construction},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Class;
use std::sync::Arc;

const THREAD: &str = "Ljava/lang/Thread;";

fn invoke(e: &mut Engine, receiver: u64, opcode: u16) -> Result<Returned, Error> {
    let source = bootstrap_method_source(THREAD, "start", "V", "V");
    let mut method = ordinary("(Ljava/lang/Object;)V", 1, 1, &[opcode, 0, 0, 0xe]);
    method.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "java/lang/Object",
        &method,
        Some(&source),
        &[Register::Reference(receiver)],
        Some(e),
    )
}

#[test]
fn null_and_already_attached_receivers_raise_without_rebinding_or_holding_locks() {
    let mut e = Engine::new().unwrap();
    let main = crate::jni::start_main(&mut e).unwrap();
    for (receiver, op, expected) in [
        (0, 0x106e, "java/lang/NullPointerException"),
        (main, 0x0174, "java/lang/IllegalThreadStateException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, receiver, op) else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&object].class, expected);
        assert_eq!(crate::java::thread_current::current(&e).unwrap(), main);
        assert!(monitor::unlocked(&e, main).unwrap());
        assert_eq!(crate::jni::pending(&e), None);
    }
}

#[test]
fn start_dispatches_to_the_override_and_super_reads_the_base_started_field() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let mut method = ordinary("()V", 1, 1, &[0xe]);
    method.name = "start".into();
    method.access_flags = 1;
    method.code.as_mut().unwrap().outgoing = 1;
    let mut class = RuntimeClass::new(Class {
        name: "Ltest/Worker;".into(),
        parent: Some(THREAD.into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![method],
    })
    .unwrap();
    class.source = Some(Arc::new(bootstrap_method_source(THREAD, "start", "V", "V")));
    e.java_methods.classes.insert("test/Worker".into(), class);
    let peer = instances::allocate(&mut e, "java/lang/Object", "Ltest/Worker;").unwrap();
    e.java_instances.values.get_mut(&peer).unwrap().construction = Construction::Complete;
    assign(
        &mut e,
        peer,
        "java/lang/Thread",
        "started",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    assert_eq!(invoke(&mut e, peer, 0x106e).unwrap(), Returned::Void);
    // Replace the override body with invoke-super/range followed by return-void.
    let class = e.java_methods.classes.get_mut("test/Worker").unwrap();
    Arc::make_mut(&mut class.definition).methods[0]
        .code
        .as_mut()
        .unwrap()
        .units = vec![0x0175, 0, 0, 0xe];
    let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, peer, 0x0174) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalThreadStateException"
    );
    assert!(monitor::unlocked(&e, peer).unwrap());
}

fn child(e: &mut Engine) -> u64 {
    let id = instances::allocate(e, "java/lang/Thread", THREAD).unwrap();
    let target = droidvm_apk::dex::MemberReference {
        owner: THREAD.into(),
        name: "<init>".into(),
        descriptor: "(Ljava/lang/Runnable;)V".into(),
    };
    assert!(
        crate::java::constructors::invoke_argument(e, &target, id, Some(Value::Reference(0)))
            .unwrap()
    );
    id
}

fn assert_state(e: &Engine, id: u64, started: bool, live: bool, unstarted: i32) {
    let field = |name: &str, ty: &str| {
        &e.java_instances.values[&id].fields[&("java/lang/Thread".into(), name.into(), ty.into())]
    };
    assert_eq!(field("started", "Z"), &Value::Boolean(started));
    assert_eq!(field("nativePeer", "J") != &Value::Long(0), live);
    let Value::Reference(group) = field("group", "Ljava/lang/ThreadGroup;") else {
        panic!()
    };
    let counts = |name: &str| {
        &e.java_instances.values[group].fields
            [&("java/lang/ThreadGroup".into(), name.into(), "I".into())]
    };
    assert_eq!(counts("nthreads"), &Value::Int(1 + i32::from(live)));
    assert_eq!(counts("nUnstartedThreads"), &Value::Int(unstarted));
    assert_eq!(e.pending_java_threads(), usize::from(live));
    assert!(monitor::unlocked(e, id).unwrap());
    assert!(monitor::unlocked(e, *group).unwrap());
}

#[test]
fn creation_failure_rolls_back_and_success_keeps_started_after_exit() {
    let mut e = Engine::new().unwrap();
    let parent = crate::jni::start_main(&mut e).unwrap();
    let id = child(&mut e);
    assert_state(&e, id, false, false, 1);
    assign(
        &mut e,
        id,
        "java/lang/Thread",
        "stackSize",
        "J",
        Value::Long(65536),
    )
    .unwrap();
    assert!(matches!(
        invoke(&mut e, id, 0x106e),
        Err(Error::Scheduler(_))
    ));
    assert_state(&e, id, false, false, 1);
    assign(
        &mut e,
        id,
        "java/lang/Thread",
        "stackSize",
        "J",
        Value::Long(0),
    )
    .unwrap();
    assert_eq!(invoke(&mut e, id, 0x0174).unwrap(), Returned::Void);
    assert_state(&e, id, true, true, 0);
    for live in [true, false] {
        if !live {
            assert_eq!(e.run_pending_java_threads(1).unwrap(), 1);
        }
        let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, id, 0x106e) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalThreadStateException"
        );
        assert_eq!(crate::java::thread_current::current(&e).unwrap(), parent);
        assert_state(&e, id, true, live, 0);
    }
}
