use super::{assign, counts, field, message, queue, reference, Value, MESSAGE, MSG, OWNER};
use crate::java::{
    bootstrap::handler::send::filter_messages,
    bytecode::{
        Register::{Reference, Word},
        Returned,
    },
    constructors::throwable,
};

#[test]
fn removal_uses_token_identity_and_recovers_queue_tail_and_pool_order() {
    for track in [false, true] {
        let (mut e, q, s, a) = queue(track);
        let token = e.new_string("x").unwrap();
        let other = e.new_string("x").unwrap();
        assert_ne!(token, other);
        let mut enqueue = |handler, obj| {
            e.enqueue_handler_message_at(handler, 7, 0, 0, obj, 42)
                .unwrap()
        };
        let head = enqueue(a, token);
        let second = enqueue(a, token);
        let keep = enqueue(s, token);
        let middle = enqueue(a, token);
        let last = enqueue(a, other);
        let tail = enqueue(a, token);
        counts(&mut e, q, 6, 5);
        let args = [Word(7), Reference(token)];
        assert!(matches!(
            filter_messages(&mut e, a, "hasMessages", &args),
            Ok(Returned::Word(1))
        ));
        counts(&mut e, q, 6, 5);
        filter_messages(&mut e, a, "removeMessages", &args).unwrap();
        assert!(matches!(
            filter_messages(&mut e, a, "hasMessages", &args),
            Ok(Returned::Word(0))
        ));
        counts(&mut e, q, 2, 1);
        assert_eq!(reference(&e, q, OWNER, "mMessages", MSG).unwrap(), keep);
        assert_eq!(reference(&e, keep, MESSAGE, "next", MSG).unwrap(), last);
        assert_eq!(reference(&e, q, OWNER, "mLast", MSG).unwrap(), last);
        for id in [tail, middle, second, head] {
            assert_eq!(message::obtain(&mut e, None).unwrap(), id);
            assert_eq!(field(&e, id, MESSAGE, "flags", "I").unwrap(), Value::Int(0));
            assert_eq!(
                reference(&e, id, MESSAGE, "obj", "Ljava/lang/Object;").unwrap(),
                0
            );
        }
        let after = e.enqueue_handler_message_at(s, 8, 0, 0, 0, 42).unwrap();
        assert_eq!(e.take_due_looper_message().unwrap(), Some(keep));
        filter_messages(&mut e, s, "removeCallbacksAndMessages", &[Word(0)]).unwrap();
        assert_eq!(message::obtain(&mut e, None).unwrap(), after);
        filter_messages(&mut e, a, "removeMessages", &[Word(7)]).unwrap();
        counts(&mut e, q, 0, 0);
        for key in ["mMessages", "mLast"] {
            assert_eq!(reference(&e, q, OWNER, key, MSG).unwrap(), 0);
        }
    }
}

#[test]
fn null_callback_lookup_and_shared_handler_removals_follow_their_overloads() {
    let (mut e, q, s, _) = queue(true);
    e.enqueue_handler_message_at(s, 7, 0, 0, 0, 42).unwrap();
    assign(
        &mut e,
        s,
        "android/os/Handler",
        "mIsShared",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    assert!(matches!(
        filter_messages(&mut e, s, "hasCallbacks", &[Word(0)]),
        Ok(Returned::Word(1))
    ));
    filter_messages(&mut e, s, "removeCallbacks", &[Reference(0)]).unwrap();
    for (name, args) in [
        ("removeMessages", &[Word(7), Word(0)][..]),
        ("removeCallbacksAndMessages", &[Reference(0)][..]),
    ] {
        let Err(crate::Error::UncaughtJavaException { object }) =
            filter_messages(&mut e, s, name, args)
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        let text = throwable::message(&mut e, object).unwrap();
        let expected="Null argument disallowed for shared handler. Consider creating your own Handler instance.";
        assert!(crate::strings::contents(&e, text)
            .unwrap()
            .iter()
            .copied()
            .eq(expected.encode_utf16()));
    }
    counts(&mut e, q, 1, 0);
    filter_messages(&mut e, s, "removeMessages", &[Word(7)]).unwrap();
    counts(&mut e, q, 0, 0);
}
