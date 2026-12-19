mod cancellation;
use super::{
    assign,
    enqueue::{field, reference},
    Engine, Value, ATOMIC, OWNER,
};
use crate::{java::bootstrap::message, jni, QueueBuild};
use std::time::Duration;
const MESSAGE: &str = "android/os/Message";
const MSG: &str = "Landroid/os/Message;";

fn clock(e: &mut Engine, ms: u64) {
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(ms))
        .unwrap();
}

fn queue(track: bool) -> (Engine, u64, u64, u64) {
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
    e.configure_message_queue_tail_tracking(track).unwrap();
    e.configure_perfetto_sdk_tracing_v2(false).unwrap();
    clock(&mut e, 42);
    let queue = reference(
        &e,
        looper,
        "android/os/Looper",
        "mQueue",
        "Landroid/os/MessageQueue;",
    )
    .unwrap();
    let sync = e.new_thread_handler(false).unwrap();
    let asynchronous = e.new_thread_handler(true).unwrap();
    (e, queue, sync, asynchronous)
}

fn counts(e: &mut Engine, q: u64, total: i64, asynchronous: i32) {
    let counter = reference(e, q, OWNER, "mMessageCount", ATOMIC).unwrap();
    assert_eq!(e.atomic_long_value(counter).unwrap(), total);
    assert_eq!(
        field(e, q, OWNER, "mAsyncMessageCount", "I").unwrap(),
        Value::Int(asynchronous)
    );
}

#[test]
fn handler_posts_copy_tokens_and_senders_without_losing_async_flags() {
    use crate::java::bootstrap::{handler::send, work_source};
    use crate::java::bytecode::Register::{Reference, Word};
    let (mut e, queue, s, a) = queue(false);
    let runnable = crate::java::thread_current::current(&e).unwrap();
    let token = e.new_string("dispatch-token").unwrap();
    let timed = [Reference(runnable), Reference(token), Word(8), Word(0)];
    let (msg, when) = send::prepare(&mut e, "postDelayed", &timed).unwrap();
    assert_eq!(when, 50);
    work_source::restore(&mut e, 137).unwrap();
    send::deliver(&mut e, a, msg, when).unwrap();
    assert_eq!(
        reference(&e, msg, MESSAGE, "callback", "Ljava/lang/Runnable;").unwrap(),
        runnable
    );
    assert_eq!(
        reference(&e, msg, MESSAGE, "obj", "Ljava/lang/Object;").unwrap(),
        token
    );
    assert_eq!(
        field(&e, msg, MESSAGE, "workSourceUid", "I").unwrap(),
        Value::Int(137)
    );
    assert_eq!(
        field(&e, msg, MESSAGE, "flags", "I").unwrap(),
        Value::Int(3)
    );
    let manual = message::obtain(&mut e, None).unwrap();
    assign(&mut e, manual, MESSAGE, "flags", "I", Value::Int(2)).unwrap();
    work_source::restore(&mut e, 314).unwrap();
    send::deliver(&mut e, s, manual, 42).unwrap();
    counts(&mut e, queue, 2, 2);
    assert_eq!(e.take_due_looper_message().unwrap(), Some(manual));
    assert_eq!(
        field(&e, manual, MESSAGE, "flags", "I").unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        field(&e, manual, MESSAGE, "workSourceUid", "I").unwrap(),
        Value::Int(314)
    );
    assert_eq!(e.take_due_looper_message().unwrap(), None);
    clock(&mut e, 50);
    assert_eq!(e.take_due_looper_message().unwrap(), Some(msg));
    counts(&mut e, queue, 0, 0);
}

#[test]
fn handler_delay_wraps_as_java_long_and_duplicate_sends_never_relink() {
    use crate::java::bootstrap::handler::send;
    use crate::java::bytecode::Register::Word;
    use crate::java::constructors::throwable;
    use crate::Error;
    let (mut e, queue, s, _) = queue(true);
    let args = [Word(8), Word(u32::MAX), Word(i32::MAX as u32)];
    let (_, when) = send::prepare(&mut e, "sendEmptyMessageDelayed", &args).unwrap();
    assert_eq!(when, i64::MAX.wrapping_add(42));
    let (msg, when) = send::prepare(
        &mut e,
        "sendEmptyMessageAtTime",
        &[Word(7), Word(60_044), Word(0)],
    )
    .unwrap();
    send::deliver(&mut e, s, msg, when).unwrap();
    let Err(Error::UncaughtJavaException { object }) = send::deliver(&mut e, s, msg, 0) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    let text = throwable::message(&mut e, object).unwrap();
    let expected =
        "{ when=+1m0s2ms what=7 target=android.os.Handler } This message is already in use.";
    assert!(crate::strings::contents(&e, text)
        .unwrap()
        .iter()
        .copied()
        .eq(expected.encode_utf16()));
    counts(&mut e, queue, 1, 0);
    assert_eq!(e.take_due_looper_message().unwrap(), None);
    clock(&mut e, 60_044);
    assert_eq!(e.take_due_looper_message().unwrap(), Some(msg));
    counts(&mut e, queue, 0, 0);
}

#[test]
fn mixed_due_messages_keep_payload_order_and_in_use_state() {
    for track in [false, true] {
        let (mut e, q, s, a) = queue(track);
        assert_eq!(e.take_due_looper_message().unwrap(), None);
        let obj = e.new_string("payload").unwrap();
        let late = e.enqueue_handler_message_at(s, 5, 0, 0, 0, 43).unwrap();
        let first = e.enqueue_handler_message_at(s, 1, 12, 34, obj, 42).unwrap();
        let second = e.enqueue_handler_message_at(a, 2, 0, 0, 0, 42).unwrap();
        let third = e.enqueue_handler_message_at(s, 3, 0, 0, 0, 42).unwrap();
        let front = e.enqueue_handler_message_at(s, 4, 0, 0, 0, 0).unwrap();
        counts(&mut e, q, 5, 1);
        for (name, v) in [
            ("what", 1),
            ("arg1", 12),
            ("arg2", 34),
            ("workSourceUid", -1),
        ] {
            assert_eq!(field(&e, first, MESSAGE, name, "I").unwrap(), Value::Int(v));
        }
        assert_eq!(
            reference(&e, first, MESSAGE, "obj", "Ljava/lang/Object;").unwrap(),
            obj
        );
        for (expected, handler, total, async_count) in [
            (front, s, 4, 1),
            (first, s, 3, 1),
            (second, a, 2, 0),
            (third, s, 1, 0),
        ] {
            assert_eq!(e.take_due_looper_message().unwrap(), Some(expected));
            counts(&mut e, q, total, async_count);
            assert_eq!(
                reference(&e, expected, MESSAGE, "target", "Landroid/os/Handler;").unwrap(),
                handler
            );
            assert_eq!(reference(&e, expected, MESSAGE, "next", MSG).unwrap(), 0);
            assert_eq!(
                field(&e, expected, MESSAGE, "flags", "I").unwrap(),
                Value::Int(if handler == a { 3 } else { 1 })
            );
        }
        assert_eq!(e.take_due_looper_message().unwrap(), None);
        assert_eq!(reference(&e, q, OWNER, "mMessages", MSG).unwrap(), late);
        counts(&mut e, q, 1, 0);
        clock(&mut e, 43);
        assert_eq!(e.take_due_looper_message().unwrap(), Some(late));
        assert_eq!(reference(&e, q, OWNER, "mLast", MSG).unwrap(), 0);
        counts(&mut e, q, 0, 0);
        assert_eq!(e.take_due_looper_message().unwrap(), None);
    }
}

#[test]
fn a_head_barrier_allows_only_due_asynchronous_messages() {
    // CombinedMessageQueue/MessageQueue.java:1131–1168. Legacy barriers
    // are in-use Messages with null targets, outside mMessageCount.
    for track in [false, true] {
        let (mut e, q, s, a) = queue(track);
        let held = e.enqueue_handler_message_at(s, 1, 0, 0, 0, 42).unwrap();
        let barrier = message::obtain(&mut e, None).unwrap();
        assign(&mut e, barrier, MESSAGE, "flags", "I", Value::Int(1)).unwrap();
        assign(
            &mut e,
            barrier,
            MESSAGE,
            "next",
            MSG,
            Value::Reference(held),
        )
        .unwrap();
        assign(
            &mut e,
            q,
            OWNER,
            "mMessages",
            MSG,
            Value::Reference(barrier),
        )
        .unwrap();
        let future = e.enqueue_handler_message_at(a, 2, 0, 0, 0, 45).unwrap();
        let due = e.enqueue_handler_message_at(a, 3, 0, 0, 0, 42).unwrap();
        counts(&mut e, q, 3, 2);
        assert_eq!(e.take_due_looper_message().unwrap(), Some(due));
        assert_eq!(reference(&e, held, MESSAGE, "next", MSG).unwrap(), future);
        assert_eq!(e.take_due_looper_message().unwrap(), None);
        counts(&mut e, q, 2, 1);
        clock(&mut e, 45);
        assert_eq!(e.take_due_looper_message().unwrap(), Some(future));
        assert_eq!(reference(&e, q, OWNER, "mLast", MSG).unwrap(), held);
        assert_eq!(reference(&e, q, OWNER, "mMessages", MSG).unwrap(), barrier);
        assert_eq!(e.take_due_looper_message().unwrap(), None);
        counts(&mut e, q, 1, 0);
    }
}

#[test]
fn zero_timeout_drains_native_wake_and_invalid_handles_preserve_the_head() {
    let (mut e, q, s, _) = queue(true);
    let Value::Long(ptr) = field(&e, q, OWNER, "mPtr", "J").unwrap() else {
        panic!()
    };
    e.wake_native_message_queue(ptr as u64).unwrap();
    assert_eq!(e.take_due_looper_message().unwrap(), None);
    assert!(!e.drain_queue_wake(ptr as u64).unwrap());
    let id = e.enqueue_handler_message_at(s, 1, 0, 0, 0, 42).unwrap();
    e.destroy_native_message_queue(ptr as u64).unwrap();
    assert!(e.take_due_looper_message().is_err());
    counts(&mut e, q, 1, 0);
    assert_eq!(reference(&e, q, OWNER, "mMessages", MSG).unwrap(), id);
}

#[test]
fn activity_thread_handler_uses_the_same_queue_without_dispatch() {
    let (mut e, q, _, a) = queue(true);
    e.configure_debug_store_enabled(false).unwrap();
    e.configure_hardware_timeout(None).unwrap();
    let thread = e.new_detached_activity_thread().unwrap();
    let handler = reference(
        &e,
        thread,
        "android/app/ActivityThread",
        "mH",
        "Landroid/app/ActivityThread$H;",
    )
    .unwrap();
    let one = e
        .enqueue_handler_message_at(handler, 1, 0, 0, 0, 42)
        .unwrap();
    let two = e.enqueue_handler_message_at(a, 2, 0, 0, 0, 42).unwrap();
    let three = e
        .enqueue_handler_message_at(handler, 3, 0, 0, 0, 42)
        .unwrap();
    counts(&mut e, q, 3, 1);
    for msg in [one, two, three] {
        assert_eq!(e.take_due_looper_message().unwrap(), Some(msg));
    }
    counts(&mut e, q, 0, 0);
}

#[test]
fn invalid_queue_states_and_missing_thread_binding_cannot_consume_a_message() {
    let mut empty = Engine::new().unwrap();
    jni::start_main(&mut empty).unwrap();
    assert!(empty.take_due_looper_message().is_err());
    let (mut e, q, s, _) = queue(true);
    let msg = e.enqueue_handler_message_at(s, 1, 0, 0, 0, 42).unwrap();
    for name in ["mBlocked", "mQuitting", "mUseConcurrent"] {
        assign(&mut e, q, OWNER, name, "Z", Value::Boolean(true)).unwrap();
        assert!(e.take_due_looper_message().is_err());
        assert!(e.enqueue_handler_message_at(s, 2, 0, 0, 0, 42).is_err());
        counts(&mut e, q, 1, 0);
        assign(&mut e, q, OWNER, name, "Z", Value::Boolean(false)).unwrap();
    }
    assert_eq!(e.take_due_looper_message().unwrap(), Some(msg));
}

#[test]
fn dispatch_one_due_message_restores_the_caller_and_recycles_only_after_delivery() {
    use crate::java::bootstrap::work_source;
    let (mut e, q, s, a) = queue(true);
    e.configure_application_uid(10_000).unwrap();
    work_source::restore(&mut e, 321).unwrap();
    let first = e.enqueue_handler_message_at(s, 51, 7, 8, 0, 42).unwrap();
    let delayed = e.enqueue_handler_message_at(a, 52, 0, 0, 0, 43).unwrap();
    work_source::restore(&mut e, 654).unwrap();
    assert!(e.dispatch_one_due_message().unwrap());
    assert_eq!(work_source::uid(&mut e).unwrap(), 654);
    let looper = e.my_looper().unwrap();
    assert_eq!(
        field(&e, looper, "android/os/Looper", "mInLoop", "Z").unwrap(),
        Value::Boolean(false)
    );
    counts(&mut e, q, 1, 1);
    assert!(!e.dispatch_one_due_message().unwrap());
    assert_eq!(message::obtain(&mut e, None).unwrap(), first);
    assert_eq!(
        field(&e, first, MESSAGE, "what", "I").unwrap(),
        Value::Int(0)
    );
    assert_eq!(
        reference(&e, first, MESSAGE, "target", "Landroid/os/Handler;").unwrap(),
        0
    );
    assert_eq!(
        field(&e, delayed, MESSAGE, "what", "I").unwrap(),
        Value::Int(52)
    );
    clock(&mut e, 43);
    assert!(e.dispatch_one_due_message().unwrap());
    assert_eq!(message::obtain(&mut e, None).unwrap(), delayed);
    counts(&mut e, q, 0, 0);
}

#[test]
fn dispatch_preflight_rejects_missing_identity_and_unsupported_logging_without_dequeue() {
    let (mut e, q, s, _) = queue(false);
    let msg = e.enqueue_handler_message_at(s, 1, 0, 0, 0, 42).unwrap();
    assert!(matches!(
        e.dispatch_one_due_message(),
        Err(crate::Error::DeviceProfile(_))
    ));
    e.configure_application_uid(10_000).unwrap();
    e.properties
        .test_property("log.looper.any.main.slow", "0")
        .unwrap();
    assert!(matches!(
        e.dispatch_one_due_message(),
        Err(crate::Error::JavaLinkingUnavailable(_))
    ));
    counts(&mut e, q, 1, 0);
    assert_eq!(e.take_due_looper_message().unwrap(), Some(msg));
}
