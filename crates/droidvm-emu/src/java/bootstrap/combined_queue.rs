//! Android 16 CombinedMessageQueue/MessageQueue.java:637,2481–2499,
//! 2568–2631,2639–2659 and 2722–2733.
mod dequeue;
pub(super) mod enqueue;
pub(super) mod filter;
mod instance;
#[cfg(test)]
mod mixed_tests;
use super::{class_value::store, invoke};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const OWNER: &str = "android/os/MessageQueue";
const STACK: &str = "android/os/MessageQueue$StackNode";
const STATE: &str = "android/os/MessageQueue$StateNode";
const COUNTS: &str = "android/os/MessageQueue$MessageCounts";
const HANDLE: &str = "Ljava/lang/invoke/VarHandle;";
const STATE_T: &str = "Landroid/os/MessageQueue$StateNode;";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicLong;";
fn handles(e: &mut Engine, owner: &str, fields: &[(&str, &str, &str)]) -> Result<(), Error> {
    let lookup = invoke::caller_lookup(e, owner)?;
    for &(out, key, ty) in fields {
        let h = invoke::find_field_handle(e, lookup, owner, key, ty)?;
        store(e, owner, out, HANDLE, Operand::Reference(h))?;
    }
    Ok(())
}
fn node(e: &mut Engine, chain: &[&str], kind: i32) -> Result<u64, Error> {
    construct(e, chain, |e, id, class| {
        if class == STACK {
            assign(e, id, STACK, "mType", "I", Value::Int(kind))?;
        }
        Ok(())
    })
}
pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner == COUNTS {
        return handles(e, owner, &[("sCounts", "mCountsValue", "J")]);
    }
    if owner != OWNER {
        return Err(Error::InvalidJavaMethod(owner.into()));
    }
    let counter = e.new_atomic_long(0)?;
    store(
        e,
        OWNER,
        "mMessagesDelivered",
        ATOMIC,
        Operand::Reference(counter),
    )?;
    for (field, kind) in [("sStackStateActive", 1), ("sStackStateParked", 2)] {
        let id = node(e, &[STACK, STATE], kind)?;
        store(e, OWNER, field, STATE_T, Operand::Reference(id))?;
    }
    handles(
        e,
        OWNER,
        &[(
            "sState",
            "mStateValue",
            "Landroid/os/MessageQueue$StackNode;",
        )],
    )?;
    handles(
        e,
        OWNER,
        &[
            ("sNextInsertSeq", "mNextInsertSeqValue", "J"),
            ("sNextFrontInsertSeq", "mNextFrontInsertSeqValue", "J"),
        ],
    )?;
    handles(e, OWNER, &[("sQuitting", "mQuittingValue", "Z")])
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::classes::{initialize_engine, State},
        QueueBuild,
    };
    fn configure(e: &mut Engine) -> Result<(), Error> {
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )?;
        Ok(())
    }
    fn get(e: &Engine, owner: &str, name: &str, ty: &str) -> u64 {
        let Value::Reference(id) = e.java_methods.classes[owner].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        id
    }
    #[test]
    fn only_explicit_combined_build_installs_this_layout() {
        let mut e = Engine::new().unwrap();
        assert!(!e.java_methods.classes.contains_key(OWNER));
        e.configure_queue_mode(QueueBuild::Legacy, None).unwrap();
        assert!(!e.java_methods.classes.contains_key(OWNER));
        let mut e = Engine::new().unwrap();
        let other = e.java_methods.classes["android/os/Looper"].clone();
        e.java_methods.classes.insert(STATE.into(), other);
        assert!(configure(&mut e).is_err());
        assert_eq!(e.queue_mode(), None);
        assert!(!e.java_methods.classes.contains_key(OWNER));
    }
    #[test]
    fn combined_build_initializes_stack_sentinels_and_binds_real_fields() {
        let mut e = Engine::new().unwrap();
        configure(&mut e).unwrap();
        initialize_engine(&mut e, OWNER, 1).unwrap();
        let counter = get(&e, OWNER, "mMessagesDelivered", ATOMIC);
        assert_eq!(e.atomic_long_value(counter).unwrap(), 0);
        for (field, kind) in [("sStackStateActive", 1), ("sStackStateParked", 2)] {
            let id = get(&e, OWNER, field, STATE_T);
            assert_eq!(
                e.java_instances.values[&id].fields[&(STACK.into(), "mType".into(), "I".into())],
                Value::Int(kind)
            );
        }
        assert_eq!(e.java_methods.classes[COUNTS].state, State::Uninitialized);
        initialize_engine(&mut e, COUNTS, 1).unwrap();
        for (owner, out, key) in [
            (OWNER, "sState", "mStateValue"),
            (OWNER, "sNextInsertSeq", "mNextInsertSeqValue"),
            (OWNER, "sNextFrontInsertSeq", "mNextFrontInsertSeqValue"),
            (OWNER, "sQuitting", "mQuittingValue"),
            (COUNTS, "sCounts", "mCountsValue"),
        ] {
            let handle = get(&e, owner, out, HANDLE);
            let resolved = &e.java_methods.field_handles[&handle];
            assert_eq!(resolved.name, key);
            assert_eq!(resolved.owner, owner);
        }
    }
}
