//! Android 16 CleanerFactory.java:37–66, Cleaner.java:132–155,212–237.
//! System registrations use FinalizerReference.queue, not a dedicated
//! Cleaner thread. Allocation never runs a cleanup action.
use super::class_value::store;
use crate::java::{
    assignability, classes,
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    instances::Construction,
    monitor,
    values::Value,
};
use crate::{Engine, Error};

const FACTORY: &str = "jdk/internal/ref/CleanerFactory";
const CLEANER: &str = "java/lang/ref/Cleaner";
const CLEANER_T: &str = "Ljava/lang/ref/Cleaner;";
const IMPL: &str = "jdk/internal/ref/CleanerImpl";
const IMPL_T: &str = "Ljdk/internal/ref/CleanerImpl;";
const FUNCTION: &str = "Ljava/util/function/Function;";
const REFERENCE: &str = "java/lang/ref/Reference";
const FINAL: &str = "java/lang/ref/FinalizerReference";
const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";
const PHANTOM: &str = "jdk/internal/ref/PhantomCleanable";
const LINK: &str = "Ljdk/internal/ref/PhantomCleanable;";
const ENTRY: &str = "jdk/internal/ref/CleanerImpl$PhantomCleanableRef";
const RUN: &str = "Ljava/lang/Runnable;";
const OBJ: &str = "Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid system cleaner registration".into())
}

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let value = if id == 0 {
        e.java_methods.classes[owner]
            .fields
            .get(&(name.into(), ty.into()))
    } else {
        e.java_instances
            .values
            .get(&id)
            .filter(|o| o.construction == Construction::Complete)
            .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
    };
    match value {
        Some(Value::Reference(v)) => Ok(*v),
        _ => Err(invalid()),
    }
}

// Cleaner.java:137–144, CleanerImpl.java:70–85.
pub(super) fn install_access(e: &mut Engine) -> Result<(), Error> {
    let access = construct(e, &["java/lang/ref/Cleaner$1"], |_, _, _| Ok(()))?;
    classes::initialize_engine(e, IMPL, e.current_tid)?;
    if field(e, 0, IMPL, "cleanerImplAccess", FUNCTION)? != 0 {
        return Err(invalid());
    }
    store(
        e,
        IMPL,
        "cleanerImplAccess",
        FUNCTION,
        Operand::Reference(access),
    )
}

fn implementation(e: &Engine, cleaner: u64) -> Result<u64, Error> {
    let access = field(e, 0, IMPL, "cleanerImplAccess", FUNCTION)?;
    if !e.java_instances.values.get(&access).is_some_and(|o| {
        o.class == "java/lang/ref/Cleaner$1" && o.construction == Construction::Complete
    }) {
        return Err(invalid());
    }
    field(e, cleaner, CLEANER, "impl", IMPL_T)
}

// CleanerImpl.java:100–104,133–144. The system start overload only
// checks identity. The sentinel has no referent, queue or action.
pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, CLEANER, e.current_tid)?;
    classes::initialize_engine(e, FINAL, e.current_tid)?;
    let queue = field(e, 0, FINAL, "queue", QUEUE)?;
    if queue == 0 {
        return Err(invalid());
    }
    let mut allocated = 0;
    let cleaner = construct(e, &[CLEANER], |e, id, owner| {
        let inner = construct(e, &[IMPL], |e, inner, class| {
            assign(e, inner, class, "queue", QUEUE, Value::Reference(queue))?;
            let head = entry(e, 0, 0, 0, 0)?;
            assign(
                e,
                inner,
                class,
                "phantomCleanableList",
                LINK,
                Value::Reference(head),
            )
        })?;
        allocated = inner;
        assign(e, id, owner, "impl", IMPL_T, Value::Reference(inner))
    })?;
    if implementation(e, cleaner)? != allocated {
        return Err(invalid());
    }
    store(
        e,
        FACTORY,
        "commonCleaner",
        CLEANER_T,
        Operand::Reference(cleaner),
    )
}

fn link(e: &mut Engine, id: u64, key: &str, value: u64) -> Result<(), Error> {
    assign(e, id, PHANTOM, key, LINK, Value::Reference(value))
}

// PhantomCleanable.java:49–95, CleanerImpl.java:188–209. Android keeps
// registrations in a circular list. The root is its own list and links.
fn entry(e: &mut Engine, head: u64, queue: u64, obj: u64, action: u64) -> Result<u64, Error> {
    construct(
        e,
        &[REFERENCE, "java/lang/ref/PhantomReference", PHANTOM, ENTRY],
        |e, id, owner| match owner {
            REFERENCE => {
                assign(e, id, owner, "referent", OBJ, Value::Reference(obj))?;
                assign(e, id, owner, "queue", QUEUE, Value::Reference(queue))
            }
            PHANTOM => {
                link(e, id, "prev", id)?;
                link(e, id, "next", id)?;
                if head == 0 {
                    return link(e, id, "list", id);
                }
                link(e, id, "list", head)?;
                monitor::synchronized(e, head, |e| {
                    let first = field(e, head, PHANTOM, "next", LINK)?;
                    if first == 0
                        || field(e, first, PHANTOM, "prev", LINK)? != head
                        || field(e, first, PHANTOM, "list", LINK)? != head
                    {
                        return Err(invalid());
                    }
                    link(e, id, "prev", head)?;
                    link(e, id, "next", first)?;
                    link(e, first, "prev", id)?;
                    link(e, head, "next", id)
                })
            }
            ENTRY => assign(e, id, owner, "action", RUN, Value::Reference(action)),
            _ => Ok(()),
        },
    )
}

impl Engine {
    /// Return the common Android system cleaner backed by the finalizer queue.
    pub fn system_cleaner(&mut self) -> Result<u64, Error> {
        classes::initialize_engine(self, FACTORY, self.current_tid)?;
        let id = field(self, 0, FACTORY, "commonCleaner", CLEANER_T)?;
        if id == 0 {
            return Err(invalid());
        }
        Ok(id)
    }

    /// Register a guest Runnable without executing it or simulating GC.
    pub fn register_system_cleaner(
        &mut self,
        cleaner: u64,
        referent: u64,
        action: u64,
    ) -> Result<u64, Error> {
        if cleaner != self.system_cleaner()? {
            return Err(invalid());
        }
        for (id, name, ty) in [(referent, "obj", OBJ), (action, "action", RUN)] {
            if id == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::null_with_message(self, name)?,
                });
            }
            if !assignability::reference(self, id, ty)? {
                return Err(invalid());
            }
        }
        let inner = implementation(self, cleaner)?;
        let head = field(self, inner, IMPL, "phantomCleanableList", LINK)?;
        let queue = field(self, inner, IMPL, "queue", QUEUE)?;
        if head == 0
            || queue == 0
            || queue != field(self, 0, FINAL, "queue", QUEUE)?
            || field(self, head, PHANTOM, "list", LINK)? != head
        {
            return Err(invalid());
        }
        entry(self, head, queue, referent, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_constructor_can_register_its_own_receiver() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let action = crate::java::thread_current::current(&e).unwrap();
        let cleaner = e.system_cleaner().unwrap();
        let mut registration = 0;
        let owner = construct(&mut e, &["java/lang/ThreadLocal"], |e, id, _| {
            crate::java::thread_local::initialize_key(e, id)?;
            registration = e.register_system_cleaner(cleaner, id, action)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            field(&e, registration, REFERENCE, "referent", OBJ).unwrap(),
            owner
        );
    }

    #[test]
    fn common_cleaner_shares_finalizer_queue_and_links_newest_first() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let action = crate::java::thread_current::current(&e).unwrap();
        let obj = e.new_string("owner").unwrap();
        let cleaner = e.system_cleaner().unwrap();
        assert_eq!(e.system_cleaner().unwrap(), cleaner);
        let inner = implementation(&e, cleaner).unwrap();
        let head = field(&e, inner, IMPL, "phantomCleanableList", LINK).unwrap();
        let queue = field(&e, 0, FINAL, "queue", QUEUE).unwrap();
        assert_ne!(queue, 0);
        assert_eq!(field(&e, head, REFERENCE, "queue", QUEUE).unwrap(), 0);
        assert!(e.register_system_cleaner(action, obj, action).is_err());
        assert!(e.register_system_cleaner(cleaner, obj, obj).is_err());
        for (a, b) in [(0, action), (obj, 0)] {
            assert!(matches!(
                e.register_system_cleaner(cleaner, a, b),
                Err(Error::UncaughtJavaException { .. })
            ));
        }
        for key in ["prev", "next", "list"] {
            assert_eq!(field(&e, head, PHANTOM, key, LINK).unwrap(), head);
        }
        let [older, newer] =
            [(); 2].map(|()| e.register_system_cleaner(cleaner, obj, action).unwrap());
        for id in [older, newer] {
            assert_eq!(field(&e, id, REFERENCE, "referent", OBJ).unwrap(), obj);
            assert_eq!(field(&e, id, REFERENCE, "queue", QUEUE).unwrap(), queue);
            assert_eq!(field(&e, id, ENTRY, "action", RUN).unwrap(), action);
            assert_eq!(field(&e, id, PHANTOM, "list", LINK).unwrap(), head);
            assert!(
                assignability::reference(&mut e, id, "Ljava/lang/ref/Cleaner$Cleanable;").unwrap()
            );
        }
        for (a, b) in [(head, newer), (newer, older), (older, head)] {
            assert_eq!(field(&e, a, PHANTOM, "next", LINK).unwrap(), b);
            assert_eq!(field(&e, b, PHANTOM, "prev", LINK).unwrap(), a);
        }
        assert!(e.claim_cleaner_runnable(newer).is_err());
    }
}
