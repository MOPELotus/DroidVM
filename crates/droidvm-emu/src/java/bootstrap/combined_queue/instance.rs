//! Android 16 `CombinedMessageQueue` instance fields and constructor (131–138).
use super::{
    assign, construct, node, Engine, Error, Value, ATOMIC, COUNTS, OWNER, STACK, STATE, STATE_T,
};
use crate::java::{
    bootstrap::{boolean, new_default},
    fields::{self, Operand},
    thread_current,
};
use crate::{QueueBuild, QueueMode};
use droidvm_apk::dex::MemberReference;

const OBJ: &str = "Ljava/lang/Object;";
const STRING: &str = "Ljava/lang/String;";
const ARRAY: &str = "Ljava/util/ArrayList;";
const SET: &str = "Ljava/util/concurrent/ConcurrentSkipListSet;";
const TIMED: &str = "android/os/MessageQueue$TimedParkStateNode";
const COMPARE: &str = "android/os/MessageQueue$MessageCompare";
const MATCHERS: [&str; 10] = [
    "MatchDeliverableMessages",
    "MatchHandlerWhatAndObject",
    "MatchHandlerWhatAndObjectEquals",
    "MatchHandlerRunnableAndObject",
    "MatchHandler",
    "MatchHandlerRunnableAndObjectEquals",
    "MatchHandlerAndObject",
    "MatchHandlerAndObjectEquals",
    "MatchAllMessages",
    "MatchAllFutureMessages",
];

fn put(e: &mut Engine, id: u64, key: &str, ty: &str, value: u64) -> Result<(), Error> {
    assign(e, id, OWNER, key, ty, Value::Reference(value))
}

fn fields_in_order(e: &mut Engine, id: u64) -> Result<(), Error> {
    let idle = new_default(e, OWNER, ARRAY)?;
    put(e, id, "mIdleHandlers", ARRAY, idle)?;
    let counter = e.new_atomic_long(0)?;
    put(e, id, "mMessageCount", ATOMIC, counter)?;
    for matcher in MATCHERS {
        let class = format!("{OWNER}${matcher}");
        let obj = construct(e, &[COMPARE, &class], |_, _, _| Ok(()))?;
        put(e, id, &format!("m{matcher}"), &format!("L{class};"), obj)?;
    }
    let timed = node(e, &[STACK, STATE, TIMED], 3)?;
    put(e, id, "mStackStateTimedPark", &format!("L{TIMED};"), timed)?;
    let Value::Reference(parked) =
        e.java_methods.classes[OWNER].fields[&("sStackStateParked".into(), STATE_T.into())]
    else {
        return Err(Error::InvalidJavaField("sStackStateParked".into()));
    };
    put(
        e,
        id,
        "mStateValue",
        "Landroid/os/MessageQueue$StackNode;",
        parked,
    )?;
    for key in ["mPriorityQueue", "mAsyncPriorityQueue"] {
        let set = e.new_skip_list_set()?;
        put(e, id, key, SET, set)?;
    }
    assign(
        e,
        id,
        OWNER,
        "mNextFrontInsertSeqValue",
        "J",
        Value::Long(-1),
    )?;
    let counts = construct(e, &[COUNTS], |_, _, _| Ok(()))?;
    put(e, id, "mMessageCounts", &format!("L{COUNTS};"), counts)?;
    for key in ["mIdleHandlersLock", "mFileDescriptorRecordsLock"] {
        let lock = new_default(e, OWNER, OBJ)?;
        put(e, id, key, OBJ, lock)?;
    }
    let atomic = "java/util/concurrent/atomic/AtomicInteger";
    let token = construct(e, &["java/lang/Number", atomic], |e, id, owner| {
        if owner == atomic {
            assign(e, id, owner, "value", "I", Value::Int(1))?;
        }
        Ok(())
    })?;
    put(
        e,
        id,
        "mNextBarrierTokenAtomic",
        "Ljava/util/concurrent/atomic/AtomicInteger;",
        token,
    )?;
    let lock = e.new_reentrant_lock(false)?;
    put(
        e,
        id,
        "mDrainingLock",
        "Ljava/util/concurrent/locks/ReentrantLock;",
        lock,
    )?;
    let condition = e.new_lock_condition(lock)?;
    put(
        e,
        id,
        "mDrainCompleted",
        "Ljava/util/concurrent/locks/Condition;",
        condition,
    )
}
fn selected(e: &mut Engine) -> Result<bool, Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: "sIsProcessAllowedToUseConcurrent".into(),
        descriptor: "Ljava/lang/Boolean;".into(),
    };
    let Operand::Reference(cached) = fields::read(e, OWNER, &field, 2)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    if cached != 0 {
        return Ok(boolean::unbox(e, cached)? != 0);
    }
    let bit = e.queue_mode() == Some(QueueMode::Concurrent);
    let boxed = boolean::value_of(e, bit)?;
    fields::write(
        e,
        OWNER,
        "initIsProcessAllowedToUseConcurrent",
        &field,
        2,
        Operand::Reference(boxed),
    )?;
    Ok(bit)
}
impl Engine {
    /// Construct an Android 16 combined queue and bind its native handle.
    /// The caller must be an attached thread in a configured process.
    pub fn new_combined_message_queue(&mut self, quit_allowed: bool) -> Result<u64, Error> {
        if !matches!(self.queue_build(), Some(QueueBuild::Combined { .. })) {
            return Err(Error::JavaLinkingUnavailable(
                "combined queue build required".into(),
            ));
        }
        let peer = thread_current::current(self)?;
        let Value::Reference(name) = self.java_instances.values[&peer].fields
            [&("java/lang/Thread".into(), "name".into(), STRING.into())]
        else {
            return Err(Error::InvalidJavaField("Thread.name".into()));
        };
        construct(self, &[OWNER], |e, id, _| {
            fields_in_order(e, id)?;
            let mode = selected(e)?;
            assign(e, id, OWNER, "mUseConcurrent", "Z", Value::Boolean(mode))?;
            assign(
                e,
                id,
                OWNER,
                "mQuitAllowed",
                "Z",
                Value::Boolean(quit_allowed),
            )?;
            let ptr = e.new_native_message_queue()?;
            let result = assign(e, id, OWNER, "mPtr", "J", Value::Long(ptr as i64))
                .and_then(|()| put(e, id, "mThreadName", STRING, name))
                .and_then(|()| {
                    assign(
                        e,
                        id,
                        OWNER,
                        "mTid",
                        "J",
                        Value::Long(i64::from(e.current_tid)),
                    )
                });
            if result.is_err() {
                e.destroy_native_message_queue(ptr)?;
            }
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jni;
    #[test]
    fn fresh_queues_share_parked_state_and_native_wake_only() {
        for concurrent in [false, true] {
            let mut e = Engine::new().unwrap();
            let peer = jni::start_main(&mut e).unwrap();
            assert!(e.new_combined_message_queue(false).is_err());
            e.configure_queue_mode(
                QueueBuild::Combined {
                    force_legacy: Some(!concurrent),
                    force_concurrent: Some(true),
                    robolectric_present: Some(false),
                },
                None,
            )
            .unwrap();
            let first = e.new_combined_message_queue(false).unwrap();
            let second = e.new_combined_message_queue(true).unwrap();
            let field = |id, key: &str| {
                e.java_instances.values[&id]
                    .fields
                    .iter()
                    .find(|((owner, n, _), _)| owner == OWNER && n == key)
                    .unwrap()
                    .1
                    .clone()
            };
            assert_eq!(
                field(first, "mThreadName"),
                e.java_instances.values[&peer].fields
                    [&("java/lang/Thread".into(), "name".into(), STRING.into())]
            );
            assert_eq!(field(first, "mTid"), Value::Long(1));
            assert_eq!(field(first, "mQuitAllowed"), Value::Boolean(false));
            assert_eq!(field(second, "mQuitAllowed"), Value::Boolean(true));
            assert_eq!(field(first, "mUseConcurrent"), Value::Boolean(concurrent));
            assert_eq!(field(first, "mStateValue"), field(second, "mStateValue"));
            assert_ne!(
                field(first, "mPriorityQueue"),
                field(first, "mAsyncPriorityQueue")
            );
            assert_eq!(field(first, "mNextFrontInsertSeqValue"), Value::Long(-1));
            for key in [
                "mMessageCounts",
                "mStackStateTimedPark",
                "mDrainingLock",
                "mDrainCompleted",
                "mPriorityQueue",
                "mMatchAllMessages",
                "mMessageCount",
            ] {
                assert_ne!(field(first, key), field(second, key));
            }
            assert!(e.java_instances.values[&first].finalizer.is_some());
            let (Value::Long(first_ptr), Value::Long(second_ptr)) =
                (field(first, "mPtr"), field(second, "mPtr"))
            else {
                panic!()
            };
            assert_ne!(first_ptr, second_ptr);
            e.wake_native_message_queue(first_ptr as u64).unwrap();
            assert!(e.drain_queue_wake(second_ptr as u64).unwrap());
        }
    }
}
