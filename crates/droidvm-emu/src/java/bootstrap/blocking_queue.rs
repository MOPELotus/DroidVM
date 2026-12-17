//! Android 16 LinkedBlockingQueue.java:123–167,244–259. The no-argument
//! overload delegates to the capacity constructor with `Integer.MAX_VALUE`.
use crate::java::{
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};

pub(in crate::java) const OWNER: &str = "java/util/concurrent/LinkedBlockingQueue";
const NODE: &str = "java/util/concurrent/LinkedBlockingQueue$Node";
const NODE_TYPE: &str = "Ljava/util/concurrent/LinkedBlockingQueue$Node;";
const COUNT: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const LOCK: &str = "Ljava/util/concurrent/locks/ReentrantLock;";
const CONDITION: &str = "Ljava/util/concurrent/locks/Condition;";

pub(in crate::java) fn initialize(e: &mut Engine, id: u64) -> Result<(), Error> {
    let count = super::new_default(e, OWNER, COUNT)?;
    assign(e, id, OWNER, "count", COUNT, Value::Reference(count))?;
    for (name, condition) in [("takeLock", "notEmpty"), ("putLock", "notFull")] {
        let lock = e.new_reentrant_lock(false)?;
        assign(e, id, OWNER, name, LOCK, Value::Reference(lock))?;
        let waiters = e.new_lock_condition(lock)?;
        assign(
            e,
            id,
            OWNER,
            condition,
            CONDITION,
            Value::Reference(waiters),
        )?;
    }
    assign(e, id, OWNER, "capacity", "I", Value::Int(i32::MAX))?;
    let node = construct(e, &[NODE], |e, node, owner| {
        assign(
            e,
            node,
            owner,
            "item",
            "Ljava/lang/Object;",
            Value::Reference(0),
        )
    })?;
    for name in ["head", "last"] {
        assign(e, id, OWNER, name, NODE_TYPE, Value::Reference(node))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{atomic, instances::Construction};
    fn field(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.construction, Construction::Complete);
        let Value::Reference(value) = obj.fields[&(obj.class.clone(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    }
    #[test]
    fn unbounded_queue_has_a_unique_dummy_node_and_two_independent_condition_queues() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let mut distinct = std::collections::HashSet::new();
        for _ in 0..2 {
            let queue = super::super::new_default(
                &mut e,
                OWNER,
                "Ljava/util/concurrent/LinkedBlockingQueue;",
            )
            .unwrap();
            let obj = &e.java_instances.values[&queue];
            assert!(obj.constructed_owners.contains("java/util/AbstractQueue"));
            assert!(obj
                .constructed_owners
                .contains("java/util/AbstractCollection"));
            assert_eq!(
                obj.fields[&(OWNER.into(), "capacity".into(), "I".into())],
                Value::Int(i32::MAX)
            );
            let count = field(&e, queue, "count", COUNT);
            assert!(distinct.insert(count));
            assert_eq!(
                atomic::access(&mut e, atomic::INTEGER, count, None).unwrap(),
                Some(0)
            );
            let head = field(&e, queue, "head", NODE_TYPE);
            assert!(distinct.insert(head));
            assert_eq!(head, field(&e, queue, "last", NODE_TYPE));
            assert_eq!(field(&e, head, "item", "Ljava/lang/Object;"), 0);
            assert_eq!(field(&e, head, "next", NODE_TYPE), 0);
            for (name, condition) in [("takeLock", "notEmpty"), ("putLock", "notFull")] {
                let lock = field(&e, queue, name, LOCK);
                let sync = field(
                    &e,
                    lock,
                    "sync",
                    "Ljava/util/concurrent/locks/ReentrantLock$Sync;",
                );
                let waiters = field(&e, queue, condition, CONDITION);
                assert!(distinct.insert(sync));
                assert_eq!(
                    field(
                        &e,
                        waiters,
                        "this$0",
                        "Ljava/util/concurrent/locks/AbstractQueuedSynchronizer;"
                    ),
                    sync
                );
            }
        }
    }
}
