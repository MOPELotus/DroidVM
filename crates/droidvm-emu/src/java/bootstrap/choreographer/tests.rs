use super::*;
use crate::{
    java::{classes, values::Value},
    jni, QueueBuild,
};

fn start(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)
}
fn call(e: &mut Engine, name: &str) -> Result<Returned, Error> {
    let method = definitions(OWNER).find(|m| m.name == name).unwrap();
    invoke(e, &method, &[])
}
fn reference(e: &mut Engine, name: &str, ty: &str) -> u64 {
    let Operand::Reference(v) = read(e, name, ty, 2).unwrap() else {
        panic!()
    };
    v
}

#[test]
fn absent_properties_use_source_defaults_only_after_explicit_binding() {
    let mut e = Engine::new().unwrap();
    assert!(matches!(start(&mut e), Err(Error::DeviceProfile(_))));
    let mut e = Engine::new().unwrap();
    e.configure_choreographer_properties(None, None, None)
        .unwrap();
    assert!(e
        .configure_choreographer_properties(Some(false), None, None)
        .is_err());
    start(&mut e).unwrap();
    for name in ["USE_VSYNC", "USE_FRAME_TIME"] {
        assert_eq!(read(&mut e, name, "Z", 3).unwrap(), Operand::Word(1));
    }
    assert_eq!(
        read(&mut e, "SKIPPED_FRAME_WARNING_LIMIT", "I", 0).unwrap(),
        Operand::Word(30)
    );
    assert_eq!(call(&mut e, "getFrameDelay").unwrap(), Returned::Wide(10));
    let tokens = ["FRAME_CALLBACK_TOKEN", "VSYNC_CALLBACK_TOKEN"]
        .map(|name| reference(&mut e, name, "Ljava/lang/Object;"));
    assert_ne!(tokens[0], tokens[1]);
    for id in tokens {
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
    }
    let titles = reference(&mut e, "CALLBACK_TRACE_TITLES", TITLES);
    assert_eq!(arrays::length(&e, titles).unwrap(), 5);
    for (i, name) in [
        "input",
        "animation",
        "insets_animation",
        "traversal",
        "commit",
    ]
    .into_iter()
    .enumerate()
    {
        let id = arrays::get_reference(&e, titles, i as i32).unwrap();
        assert_eq!(
            id,
            e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
    }
}

#[test]
fn missing_looper_throws_and_a_failed_retry_publishes_no_instance() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_choreographer_properties(Some(false), Some(false), Some(-2))
        .unwrap();
    start(&mut e).unwrap();
    for name in ["USE_VSYNC", "USE_FRAME_TIME"] {
        assert_eq!(read(&mut e, name, "Z", 3).unwrap(), Operand::Word(0));
    }
    assert_eq!(
        read(&mut e, "SKIPPED_FRAME_WARNING_LIMIT", "I", 0).unwrap(),
        Operand::Word((-2i32) as u32)
    );
    let keys = ["sThreadInstance", "sSfThreadInstance"].map(|name| reference(&mut e, name, KEY));
    assert_ne!(keys[0], keys[1]);
    let hashes = keys.map(|id| {
        e.java_instances.values[&id].fields
            [&(LOCAL.into(), "threadLocalHashCode".into(), "I".into())]
            .clone()
    });
    assert_ne!(hashes[0], hashes[1]);
    for name in ["getInstance", "getSfInstance"] {
        let Err(Error::UncaughtJavaException { object }) = call(&mut e, name) else {
            panic!()
        };
        let ex = &e.java_instances.values[&object];
        assert_eq!(ex.class, "java/lang/IllegalStateException");
        let Value::Reference(msg) = ex.fields[&(
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        )] else {
            panic!()
        };
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, msg).unwrap()).unwrap(),
            "The current thread must have a looper!"
        );
    }
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    e.prepare_main_looper().unwrap();
    for name in ["getInstance", "getSfInstance", "getInstance"] {
        assert!(
            matches!(call(&mut e,name),Err(Error::DeviceProfile(reason)) if reason.contains("frame timing"))
        );
        assert_eq!(
            call(&mut e, "getMainThreadInstance").unwrap(),
            Returned::Reference(0)
        );
    }
}

fn prepared(vsync: Option<bool>) -> (Engine, u64) {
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
    e.configure_choreographer_properties(vsync, None, None)
        .unwrap();
    start(&mut e).unwrap();
    (e, looper)
}

fn clock(e: &mut Engine) {
    use std::time::Duration;
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))
        .unwrap();
}

fn slot(e: &Engine, id: u64, name: &str) -> Value {
    let obj = &e.java_instances.values[&id];
    obj.fields
        .iter()
        .find(|((_, key, _), _)| key == name)
        .unwrap()
        .1
        .clone()
}

fn child(e: &Engine, id: u64, name: &str) -> u64 {
    let Value::Reference(value) = slot(e, id, name) else {
        panic!()
    };
    value
}

#[test]
fn vsync_requires_a_real_receiver_even_with_timing_and_clock() {
    let (mut e, _) = prepared(None);
    clock(&mut e);
    e.configure_choreographer_timing(60.0, 1).unwrap();
    for name in ["getInstance", "getSfInstance"] {
        assert!(
            matches!(call(&mut e,name),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("DisplayEventReceiver"))
        );
        assert_eq!(
            call(&mut e, "getMainThreadInstance").unwrap(),
            Returned::Reference(0)
        );
        assert_eq!(e.rt_animations_enabled, None);
    }
}

#[test]
fn disabled_vsync_binds_only_the_app_instance_to_the_main_thread() {
    let (mut e, looper) = prepared(Some(false));
    for invalid_hz in [f32::INFINITY, f32::NAN, -1.0] {
        assert!(e.configure_choreographer_timing(invalid_hz, 1).is_err());
    }
    e.configure_choreographer_timing(60.0, 2).unwrap();
    assert!(e.configure_choreographer_timing(90.0, 1).is_err());
    assert!(matches!(call(&mut e, "getInstance"), Err(Error::Clock(_))));
    clock(&mut e);
    let sf = call(&mut e, "getSfInstance").unwrap();
    assert_ne!(sf, Returned::Reference(0));
    assert_eq!(
        call(&mut e, "getMainThreadInstance").unwrap(),
        Returned::Reference(0)
    );
    let app = call(&mut e, "getInstance").unwrap();
    assert_ne!(app, sf);
    assert_eq!(call(&mut e, "getInstance").unwrap(), app);
    assert_eq!(call(&mut e, "getMainThreadInstance").unwrap(), app);
    assert_eq!(call(&mut e, "getSfInstance").unwrap(), sf);
    let Returned::Reference(id) = app else {
        panic!()
    };
    assert_eq!(child(&e, id, "mLooper"), looper);
    let handler = child(&e, id, "mHandler");
    assert_eq!(child(&e, handler, "this$0"), id);
    assert_eq!(child(&e, handler, "mLooper"), looper);
    assert_eq!(child(&e, handler, "mQueue"), child(&e, looper, "mQueue"));
    assert_eq!(slot(&e, handler, "mAsynchronous"), Value::Boolean(false));
    assert_eq!(child(&e, id, "mDisplayEventReceiver"), 0);
    assert_eq!(slot(&e, id, "mFrameScheduled"), Value::Boolean(false));
    assert_eq!(slot(&e, id, "mLastFrameTimeNanos"), Value::Long(i64::MIN));
    // The rate is a Java float, not a double.
    assert_eq!(slot(&e, id, "mFrameIntervalNanos"), Value::Long(16_666_667));
    assert_eq!(slot(&e, id, "mFPSDivisor"), Value::Int(2));
    assert_eq!(e.rt_animations_enabled, Some(false));
    let q = child(&e, id, "mCallbackQueues");
    assert_eq!(arrays::length(&e, q).unwrap(), 5);
    for i in 0..5 {
        let queue = arrays::get_reference(&e, q, i).unwrap();
        assert_eq!(child(&e, queue, "this$0"), id);
        assert_eq!(child(&e, queue, "mHead"), 0);
        if i > 0 {
            assert_ne!(queue, arrays::get_reference(&e, q, i - 1).unwrap());
        }
    }
}

#[test]
fn constructor_timelines_use_guest_nanos_without_publishing_a_vsync() {
    let (mut e, _) = prepared(Some(false));
    e.configure_choreographer_timing(0.0, -3).unwrap();
    clock(&mut e);
    let Returned::Reference(id) = call(&mut e, "getInstance").unwrap() else {
        panic!()
    };
    assert_eq!(slot(&e, id, "mFrameIntervalNanos"), Value::Long(i64::MAX));
    assert_eq!(slot(&e, id, "mFPSDivisor"), Value::Int(1));
    assert_eq!(e.rt_animations_enabled, Some(true));
    let event = child(&e, id, "mLastVsyncEventData");
    assert_eq!(slot(&e, event, "frameTimelinesLength"), Value::Int(1));
    assert_eq!(slot(&e, event, "frameInterval"), Value::Long(-1));
    let lines = child(&e, event, "frameTimelines");
    let raw = child(&e, child(&e, id, "mFrameData"), "mFrameTimelines");
    assert_eq!(arrays::length(&e, lines).unwrap(), 7);
    assert_eq!(arrays::length(&e, raw).unwrap(), 7);
    for index in 0..7 {
        let a = arrays::get_reference(&e, lines, index).unwrap();
        let b = arrays::get_reference(&e, raw, index).unwrap();
        assert_eq!(slot(&e, a, "vsyncId"), Value::Long(-1));
        assert_eq!(slot(&e, a, "deadline"), Value::Long(52_000_000));
        assert_eq!(
            slot(&e, a, "expectedPresentationTime"),
            Value::Long(62_000_000)
        );
        for key in [
            "mVsyncId",
            "mDeadlineNanos",
            "mExpectedPresentationTimeNanos",
        ] {
            assert_eq!(slot(&e, b, key), Value::Long(-1));
        }
    }
    let info = child(&e, id, "mFrameInfo");
    assert_eq!(
        arrays::length(&e, child(&e, info, "frameInfo")).unwrap(),
        13
    );
    let stuffed = child(&e, child(&e, id, "mBufferStuffingState"), "isStuffed");
    assert_eq!(slot(&e, stuffed, "value"), Value::Int(0));
}

#[test]
fn frame_callback_declares_one_abstract_method_without_initializing_choreographer() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, CALLBACK, 1).unwrap();
    let class = &e.java_methods.classes[CALLBACK];
    assert_eq!(class.definition.access_flags, 0x601);
    let [method] = &class.definition.methods[..] else {
        panic!()
    };
    assert_eq!(method.name, "doFrame");
    assert_eq!(method.descriptor, "(J)V");
    assert_eq!(method.access_flags, 0x401);
    assert!(method.code.is_none());
    assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
}

fn frame_queue() -> (Engine, u64, u64, u64) {
    let (mut e, looper) = prepared(Some(false));
    clock(&mut e);
    e.configure_choreographer_timing(60.0, 1).unwrap();
    let Returned::Reference(id) = call(&mut e, "getInstance").unwrap() else {
        panic!()
    };
    let messages = child(&e, looper, "mQueue");
    let records = arrays::get_reference(&e, child(&e, id, "mCallbackQueues"), 1).unwrap();
    (e, id, messages, records)
}

#[test]
fn animation_queue_orders_actions_and_coalesces_immediate_requests() {
    for track in [false, true] {
        let (mut e, id, messages, records) = frame_queue();
        e.configure_message_queue_tail_tracking(track).unwrap();
        e.configure_perfetto_sdk_tracing_v2(false).unwrap();
        let token = reference(&mut e, "FRAME_CALLBACK_TOKEN", "Ljava/lang/Object;");
        let actions = [0; 5].map(|_| {
            construct(&mut e, &["android/view/Choreographer$3"], |_, _, _| Ok(())).unwrap()
        });
        // postCallbackDelayedInternal accepts Object, after the public type check.
        for (action, delay) in actions.into_iter().zip([10, 0, 5, 0, 10]) {
            callback::post_internal(&mut e, id, action, delay).unwrap();
        }
        assert_eq!(slot(&e, id, "mFrameScheduled"), Value::Boolean(true));
        let mut record = child(&e, records, "mHead");
        for (index, time) in [(1, 42), (3, 42), (2, 47), (0, 52), (4, 52)] {
            assert_eq!(child(&e, record, "token"), token);
            assert_eq!(child(&e, record, "action"), actions[index]);
            assert_eq!(slot(&e, record, "dueTime"), Value::Long(time));
            record = child(&e, record, "next");
        }
        assert_eq!(record, 0);
        let mut msg = child(&e, messages, "mMessages");
        let count = child(&e, messages, "mMessageCount");
        assert_eq!(e.atomic_long_value(count).unwrap(), 4);
        assert_eq!(slot(&e, messages, "mAsyncMessageCount"), Value::Int(4));
        for (when, obj, flow) in [
            (42, 0, 2),
            (47, actions[2], 3),
            (52, actions[0], 1),
            (52, actions[4], 4),
        ] {
            assert_eq!(slot(&e, msg, "when"), Value::Long(when));
            assert_eq!(
                slot(&e, msg, "what"),
                Value::Int(if obj == 0 { 0 } else { 2 })
            );
            assert_eq!(slot(&e, msg, "arg1"), Value::Int(i32::from(obj != 0)));
            assert_eq!(slot(&e, msg, "flags"), Value::Int(3));
            assert_eq!(slot(&e, msg, "workSourceUid"), Value::Int(-1));
            assert_eq!(
                child(&e, msg, "mSendingThreadName"),
                child(&e, messages, "mThreadName")
            );
            assert_eq!(child(&e, msg, "target"), child(&e, id, "mHandler"));
            assert_eq!(child(&e, msg, "obj"), obj);
            let event = child(&e, msg, "mEventId");
            assert_eq!(e.atomic_long_value(event).unwrap(), flow);
            if flow == 4 {
                assert_eq!(child(&e, messages, "mLast"), if track { msg } else { 0 });
            }
            msg = child(&e, msg, "next");
        }
        assert_eq!(msg, 0);
    }
}

#[test]
fn failed_scheduling_never_publishes_partial_lists_or_frame_flags() {
    let (mut e, id, messages, records) = frame_queue();
    let action = child(&e, id, "mLock");
    assert!(matches!(
        callback::post_internal(&mut e, id, action, 0),
        Err(Error::DeviceProfile(_))
    ));
    e.configure_message_queue_tail_tracking(true).unwrap();
    assert!(e.configure_message_queue_tail_tracking(false).is_err());
    assert!(
        matches!(callback::post_internal(&mut e,id,action,0),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("perfettoSdkTracingV2"))
    );
    e.configure_perfetto_sdk_tracing_v2(false).unwrap();
    for name in ["mUseConcurrent", "mBlocked", "mQuitting"] {
        for flag in [true, false] {
            crate::java::constructors::assign(
                &mut e,
                messages,
                "android/os/MessageQueue",
                name,
                "Z",
                Value::Boolean(flag),
            )
            .unwrap();
            if flag {
                assert!(
                    matches!(callback::post_internal(&mut e,id,action,0),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains(name))
                );
            }
        }
    }
    assert_eq!(slot(&e, id, "mFrameScheduled"), Value::Boolean(false));
    assert_eq!(child(&e, records, "mHead"), 0);
    assert_eq!(child(&e, messages, "mMessages"), 0);
    let count = child(&e, messages, "mMessageCount");
    assert_eq!(e.atomic_long_value(count).unwrap(), 0);
    callback::post_internal(&mut e, id, action, i64::MAX).unwrap();
    let record = child(&e, records, "mHead");
    assert_eq!(
        slot(&e, record, "dueTime"),
        Value::Long(i64::MAX.wrapping_add(42))
    );
    assert_eq!(slot(&e, id, "mFrameScheduled"), Value::Boolean(true));
}
