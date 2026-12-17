//! Android 16 `FinalizerReference.add` and `ReferenceQueue`'s initial sentinel.
//! Registration precedes the target constructor. GC enqueue and daemon
//! execution are separate and must not run during allocation.
use super::{class_value::store, new_default};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    monitor,
    values::Value,
};
use crate::{Engine, Error};

const REF: &str = "java/lang/ref/Reference";
const PHANTOM: &str = "java/lang/ref/PhantomReference";
const QUEUE: &str = "java/lang/ref/ReferenceQueue";
const FINAL: &str = "java/lang/ref/FinalizerReference";
const REF_T: &str = "Ljava/lang/ref/Reference;";
const QUEUE_T: &str = "Ljava/lang/ref/ReferenceQueue;";
const FINAL_T: &str = "Ljava/lang/ref/FinalizerReference;";
const OBJ: &str = "Ljava/lang/Object;";

fn reference(e: &mut Engine, leaf: &str, object: u64, queue: u64) -> Result<u64, Error> {
    construct(e, &[REF, leaf], |e, id, owner| {
        if owner == REF {
            assign(e, id, REF, "referent", OBJ, Value::Reference(object))?;
            assign(e, id, REF, "queue", QUEUE_T, Value::Reference(queue))?;
        }
        Ok(())
    })
}

pub(super) fn queue(e: &mut Engine) -> Result<(), Error> {
    let marker = reference(e, PHANTOM, 0, 0)?;
    store(
        e,
        QUEUE,
        "sQueueNextUnenqueued",
        REF_T,
        Operand::Reference(marker),
    )?;
    store(e, QUEUE, "currentTarget", OBJ, Operand::Reference(0))?;
    store(e, QUEUE, "unenqueued", REF_T, Operand::Reference(0))
}

pub(super) fn new_queue(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[QUEUE], |e, id, owner| {
        let lock = new_default(e, owner, OBJ)?;
        assign(e, id, owner, "lock", OBJ, Value::Reference(lock))
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let queue = new_queue(e)?;
    store(e, FINAL, "queue", QUEUE_T, Operand::Reference(queue))?;
    let lock = new_default(e, FINAL, OBJ)?;
    store(e, FINAL, "LIST_LOCK", OBJ, Operand::Reference(lock))?;
    store(e, FINAL, "head", FINAL_T, Operand::Reference(0))
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid finalizer registration state".into())
}
fn slot(e: &Engine, name: &str, ty: &str) -> Result<u64, Error> {
    let Some(Value::Reference(id)) = e.java_methods.classes[FINAL]
        .fields
        .get(&(name.into(), ty.into()))
    else {
        return Err(invalid());
    };
    if (*id == 0 && name == "head")
        || e.java_instances.values.get(id).is_some_and(|o| {
            o.construction == Construction::Complete && format!("L{};", o.class) == ty
        })
    {
        Ok(*id)
    } else {
        Err(invalid())
    }
}

pub(in crate::java) fn register(e: &mut Engine, object: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, FINAL, e.current_tid)?;
    let queue = slot(e, "queue", QUEUE_T)?;
    let id = reference(e, FINAL, object, queue)?;
    let publish = (|| {
        monitor::check_synchronized(e, slot(e, "LIST_LOCK", OBJ)?)?;
        let head = slot(e, "head", FINAL_T)?;
        let prev = (FINAL.into(), "prev".into(), FINAL_T.into());
        if head != 0
            && e.java_instances.values[&head].fields.get(&prev) != Some(&Value::Reference(0))
        {
            return Err(invalid());
        }
        assign(e, id, FINAL, "prev", FINAL_T, Value::Reference(0))?;
        assign(e, id, FINAL, "next", FINAL_T, Value::Reference(head))?;
        // No guest scheduling point. All fallible checks precede either link.
        store(e, FINAL, "head", FINAL_T, Operand::Reference(id))?;
        if head != 0 {
            *e.java_instances
                .values
                .get_mut(&head)
                .unwrap()
                .fields
                .get_mut(&prev)
                .unwrap() = Value::Reference(id);
        }
        Ok(id)
    })();
    if publish.is_err() {
        e.java_instances.discard_unpublished(id);
    }
    publish
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances;
    const STREAM: &str = "Ljava/io/FileInputStream;";
    fn read(e: &Engine, id: u64, c: &str, n: &str, ty: &str) -> u64 {
        let Value::Reference(r) =
            e.java_instances.values[&id].fields[&(c.into(), n.into(), ty.into())]
        else {
            panic!()
        };
        r
    }

    #[test]
    fn finalizer_list_precedes_construction_without_enqueueing() {
        let mut e = Engine::new().unwrap();
        let mut prev = 0;
        for ty in [STREAM, "Ldalvik/system/DexFile;", STREAM] {
            let object = instances::allocate(&mut e, FINAL, ty).unwrap();
            let node = slot(&e, "head", FINAL_T).unwrap();
            let queue = slot(&e, "queue", QUEUE_T).unwrap();
            assert_eq!(
                e.java_instances.values[&object].construction,
                Construction::Allocated
            );
            assert_eq!(e.java_instances.values[&object].finalizer, Some(node));
            assert_eq!(read(&e, node, REF, "queue", QUEUE_T), queue);
            assert_eq!(read(&e, node, REF, "referent", OBJ), object);
            assert_eq!(read(&e, node, FINAL, "zombie", OBJ), 0);
            assert_eq!(read(&e, node, FINAL, "prev", FINAL_T), 0);
            assert_eq!(read(&e, node, FINAL, "next", FINAL_T), prev);
            if prev != 0 {
                assert_eq!(read(&e, prev, FINAL, "prev", FINAL_T), node);
            }
            for field in ["queueNext", "pendingNext"] {
                assert_eq!(read(&e, node, REF, field, REF_T), 0);
            }
            for field in ["head", "tail"] {
                assert_eq!(read(&e, queue, QUEUE, field, REF_T), 0);
            }
            assert!(!e.java_instances.discard_unpublished(object));
            prev = node;
        }
    }
    #[test]
    fn failed_internal_constructor_preserves_a_published_referent_and_its_fields() {
        let mut e = Engine::new().unwrap();
        let first = instances::allocate(&mut e, FINAL, STREAM).unwrap();
        let previous = slot(&e, "head", FINAL_T).unwrap();
        let lock = new_default(&mut e, FINAL, OBJ).unwrap();
        let owner = "java/io/FileInputStream";
        let mut object = 0;
        let result = construct(&mut e, &["java/io/InputStream", owner], |e, id, class| {
            if class == owner {
                object = id;
                assign(e, id, class, "closeLock", OBJ, Value::Reference(lock))?;
                return Err(Error::JavaLinkingUnavailable(
                    "constructor interrupted".into(),
                ));
            }
            Ok(())
        });
        assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
        let head = slot(&e, "head", FINAL_T).unwrap();
        assert_ne!(head, previous);
        let stream = &e.java_instances.values[&object];
        assert_eq!(stream.construction, Construction::Failed);
        assert_eq!(stream.finalizer, Some(head));
        assert_eq!(read(&e, object, owner, "closeLock", OBJ), lock);
        assert_eq!(read(&e, head, REF, "referent", OBJ), object);
        assert_eq!(read(&e, head, FINAL, "next", FINAL_T), previous);
        assert_eq!(read(&e, previous, FINAL, "prev", FINAL_T), head);
        assert_eq!(read(&e, previous, REF, "referent", OBJ), first);
        assert_eq!(
            read(&e, head, REF, "queue", QUEUE_T),
            slot(&e, "queue", QUEUE_T).unwrap()
        );
        assert_eq!(read(&e, head, REF, "queueNext", REF_T), 0);
    }

    #[test]
    fn failed_registration_does_not_publish_an_instance_or_lose_the_list() {
        let mut e = Engine::new().unwrap();
        let first = instances::allocate(&mut e, FINAL, STREAM).unwrap();
        let head = slot(&e, "head", FINAL_T).unwrap();
        let count = e.java_instances.values.len();
        let key = ("LIST_LOCK".into(), OBJ.into());
        e.java_methods
            .classes
            .get_mut(FINAL)
            .unwrap()
            .fields
            .insert(key, Value::Reference(0));
        assert!(instances::allocate(&mut e, FINAL, STREAM).is_err());
        assert_eq!(e.java_instances.values.len(), count);
        assert_eq!(slot(&e, "head", FINAL_T).unwrap(), head);
        assert_eq!(read(&e, head, REF, "referent", OBJ), first);
        assert_eq!(read(&e, head, FINAL, "prev", FINAL_T), 0);
    }
}
