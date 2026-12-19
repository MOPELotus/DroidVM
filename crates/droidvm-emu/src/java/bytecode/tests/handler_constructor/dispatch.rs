use super::*;
use crate::java::{bootstrap::message, classes, constructors::assign, dispatch_message};
const MESSAGE: &str = "android/os/Message";
const TASK: &str = "Ljava/lang/Runnable;";

fn obtain(e: &mut Engine, handler: u64) -> u64 {
    classes::initialize_engine(e, MESSAGE, e.current_tid).unwrap();
    message::obtain(e, Some((handler, 42, 0))).unwrap()
}

fn task(e: &mut Engine, body: &[u16]) -> u64 {
    let mut method = ordinary("()V", 1, 1, body);
    method.name = "run".into();
    method.access_flags = 1;
    let mut class = RuntimeClass::new(Class {
        name: "Ltest/Task;".into(),
        parent: Some("Ljava/lang/Object;".into()),
        interfaces: vec![TASK.into()],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![method],
    })
    .unwrap();
    class.source = Some(Arc::new(bootstrap_method_source(TASK, "run", "V", "V")));
    e.java_methods.classes.insert("test/Task".into(), class);
    let id = instances::allocate(e, "test/Task", "Ltest/Task;").unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}

fn callback(e: &mut Engine, message: u64, id: u64) {
    assign(e, message, MESSAGE, "callback", TASK, Value::Reference(id)).unwrap();
}

fn throws(e: &mut Engine, handler: u64, msg: u64) {
    let tid = e.current_tid;
    let Err(Error::UncaughtJavaException { object }) = dispatch_message(e, handler, msg) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(e.current_tid, tid);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(jni::pending(e), None);
}

#[test]
fn runnable_throws_on_the_caller_without_recycling_the_message() {
    let (mut e, _) = fixture();
    let handler = e.main_handler().unwrap();
    let msg = obtain(&mut e, handler);
    let run = task(&mut e, &[0x12, 0x27]);
    callback(&mut e, msg, run);
    throws(&mut e, handler, msg);
    throws(&mut e, handler, msg);
    callback(&mut e, msg, 0);
    dispatch_message(&mut e, handler, msg).unwrap();
    throws(&mut e, handler, 0);
    assert!(dispatch_message(&mut e, handler, handler).is_err());
}

#[test]
fn runnable_takes_precedence_over_a_throwing_handle_message_override() {
    let (mut e, handler) = handler_child();
    let msg = obtain(&mut e, handler);
    let class = e.java_methods.classes.get_mut("test/HandlerChild").unwrap();
    Arc::make_mut(&mut class.definition).methods[1]
        .code
        .as_mut()
        .unwrap()
        .units = vec![0x12, 0x27];
    let run = task(&mut e, &[0xe]);
    callback(&mut e, msg, run);
    dispatch_message(&mut e, handler, msg).unwrap();
    callback(&mut e, msg, 0);
    throws(&mut e, handler, msg);
}

#[test]
fn override_controls_whether_to_invoke_super_dispatch_message() {
    let (mut e, handler) = handler_child();
    let msg = obtain(&mut e, handler);
    let run = task(&mut e, &[0x12, 0x27]);
    callback(&mut e, msg, run);
    let class = e.java_methods.classes.get_mut("test/HandlerChild").unwrap();
    let method = &mut Arc::make_mut(&mut class.definition).methods[1];
    method.name = "dispatchMessage".into();
    method.code.as_mut().unwrap().outgoing = 2;
    class.source = Some(Arc::new(bootstrap_method_source(
        HANDLER,
        "dispatchMessage",
        "V",
        "VL",
    )));
    dispatch_message(&mut e, handler, msg).unwrap();
    let class = e.java_methods.classes.get_mut("test/HandlerChild").unwrap();
    Arc::make_mut(&mut class.definition).methods[1]
        .code
        .as_mut()
        .unwrap()
        .units = vec![0x206f, 0, 0x10, 0xe];
    throws(&mut e, handler, msg);
}

#[test]
fn throwing_queued_callback_restores_the_loop_and_uid_without_recycling() {
    use crate::java::bootstrap::work_source;
    use std::time::Duration;
    let (mut e, looper) = fixture();
    e.configure_application_uid(10_123).unwrap();
    e.configure_message_queue_tail_tracking(true).unwrap();
    e.configure_perfetto_sdk_tracing_v2(false).unwrap();
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))
        .unwrap();
    let handler = e.main_handler().unwrap();
    let set = work_source::definitions(work_source::OWNER)
        .find(|m| m.name == "setUid")
        .unwrap();
    work_source::invoke(&mut e, &set, &[Register::Word(10_321)]).unwrap();
    let msg = e
        .enqueue_handler_message_at(handler, 1, 0, 0, 0, 42)
        .unwrap();
    work_source::invoke(&mut e, &set, &[Register::Word(10_456)]).unwrap();
    let next = e
        .enqueue_handler_message_at(handler, 2, 0, 0, 0, 42)
        .unwrap();
    // Read ThreadLocalWorkSource.getUid() in the callback. Throw only for
    // the first message's captured uid, otherwise return normally.
    let run = task(
        &mut e,
        &[0x71, 0, 0, 0x10a, 0x13, 10_321, 0x133, 4, 0x12, 0x27, 0xe],
    );
    let class = e.java_methods.classes.get_mut("test/Task").unwrap();
    Arc::make_mut(&mut class.definition).methods[0]
        .code
        .as_mut()
        .unwrap()
        .registers = 2;
    class.source = Some(Arc::new(bootstrap_method_source(
        "Landroid/os/ThreadLocalWorkSource;",
        "getUid",
        "I",
        "I",
    )));
    callback(&mut e, msg, run);
    callback(&mut e, next, run);
    let err = e.dispatch_one_due_message().unwrap_err();
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(work_source::uid(&mut e).unwrap(), 10_456);
    assert_eq!(
        e.java_instances.values[&looper].fields
            [&("android/os/Looper".into(), "mInLoop".into(), "Z".into())],
        Value::Boolean(false)
    );
    assert_eq!(
        e.java_instances.values[&msg].fields[&(MESSAGE.into(), "callback".into(), TASK.into())],
        Value::Reference(run)
    );
    assert!(e.dispatch_one_due_message().unwrap());
    assert!(!e.dispatch_one_due_message().unwrap());
    assert_eq!(obtain(&mut e, handler), next);
    assert_ne!(obtain(&mut e, handler), msg);
}
