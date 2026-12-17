//! Android 16 ThreadPoolExecutor.java:393–407,460–599,1204–1212,
//! 1239–1248,1312–1336,2084. Construction does not prestart workers.
use super::{
    assign, construct, constructors, fields, instances, Engine, Error, MemberReference, Operand,
    Value,
};
use crate::java::{
    assignability,
    bootstrap::{
        class_value::store,
        new_default,
        time_unit::{self, UNIT},
    },
    classes,
    instances::Construction,
};

pub(super) const OWNER: &str = "java/util/concurrent/ThreadPoolExecutor";
const BASE: &str = "java/util/concurrent/AbstractExecutorService";
const ABORT: &str = "java/util/concurrent/ThreadPoolExecutor$AbortPolicy";
const HANDLER: &str = "Ljava/util/concurrent/RejectedExecutionHandler;";
const PERMISSION: &str = "Ljava/lang/RuntimePermission;";
const FACTORY: &str = "Ljava/util/concurrent/ThreadFactory;";
const LOCK: &str = "Ljava/util/concurrent/locks/ReentrantLock;";
const WORKERS: &str = "Ljava/util/HashSet;";
const TERMINATION: &str = "Ljava/util/concurrent/locks/Condition;";
const QUEUE: &str = "Ljava/util/concurrent/BlockingQueue;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let handler = construct(e, &[ABORT], |_, _, _| Ok(()))?;
    store(
        e,
        OWNER,
        "defaultHandler",
        HANDLER,
        Operand::Reference(handler),
    )?;
    let permission = instances::allocate(e, OWNER, PERMISSION)?;
    let name = e.intern_utf16_string(&"modifyThread".encode_utf16().collect::<Vec<_>>())?;
    constructors::runtime_permission(e, permission, name)?;
    store(
        e,
        OWNER,
        "shutdownPerm",
        PERMISSION,
        Operand::Reference(permission),
    )
}

fn static_reference(
    e: &mut Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    match fields::read(e, owner, &target, 2)? {
        Operand::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaObject(format!("invalid {owner}.{name}"))),
    }
}

fn put(e: &mut Engine, id: u64, name: &str, ty: &str, object: u64) -> Result<(), Error> {
    assign(e, id, OWNER, name, ty, Value::Reference(object))
}

fn initialize_members(e: &mut Engine, id: u64) -> Result<(), Error> {
    // ctlOf(RUNNING, 0), with 29 low bits reserved for the worker count.
    let ctl = super::counter(e, OWNER, -1 << 29)?;
    put(e, id, "ctl", super::ATOMIC, ctl)?;
    let lock = e.new_reentrant_lock(false)?;
    put(e, id, "mainLock", LOCK, lock)?;
    let workers = new_default(e, OWNER, WORKERS)?;
    put(e, id, "workers", WORKERS, workers)?;
    let termination = e.new_lock_condition(lock)?;
    put(e, id, "termination", TERMINATION, termination)
}

// Executors.java:98–102,162–165. The five-argument overload creates the
// default factory after evaluating the queue argument and before validation.
pub(super) fn fixed(e: &mut Engine, size: i32, factory: Option<u64>) -> Result<u64, Error> {
    // Null is a valid reference argument. The Java constructor checks the
    // size first, then throws NullPointerException for an explicit null factory.
    if let Some(factory) = factory {
        if factory != 0
            && (!assignability::reference(e, factory, FACTORY)?
                || !e
                    .java_instances
                    .values
                    .get(&factory)
                    .is_some_and(|v| v.construction == Construction::Complete))
        {
            return Err(Error::InvalidJavaObject(
                "expected a constructed ThreadFactory".into(),
            ));
        }
    }
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    classes::initialize_engine(e, UNIT, e.current_tid)?;
    let unit = static_reference(e, UNIT, "MILLISECONDS", "Ljava/util/concurrent/TimeUnit;")?;
    let queue = new_default(
        e,
        super::OWNER,
        "Ljava/util/concurrent/LinkedBlockingQueue;",
    )?;
    let factory = match factory {
        Some(id) => id,
        None => super::default_factory(e)?,
    };
    let handler = static_reference(e, OWNER, "defaultHandler", HANDLER)?;
    construct(e, &[BASE, OWNER], |e, id, owner| {
        if owner == BASE {
            return Ok(());
        }
        initialize_members(e, id)?;
        if size <= 0 {
            return Err(Error::UncaughtJavaException {
                object: constructors::throwable::argument_without_message(e)?,
            });
        }
        if factory == 0 {
            return Err(Error::UncaughtJavaException {
                object: constructors::throwable::throw_null(e)?,
            });
        }
        for field in ["corePoolSize", "maximumPoolSize"] {
            assign(e, id, OWNER, field, "I", Value::Int(size))?;
        }
        put(e, id, "workQueue", QUEUE, queue)?;
        let nanos = time_unit::to_nanos(e, unit, 0)?;
        assign(e, id, OWNER, "keepAliveTime", "J", Value::Long(nanos))?;
        put(e, id, "threadFactory", FACTORY, factory)?;
        put(e, id, "handler", HANDLER, handler)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::{atomic, classes::State},
        jni, RegisterARM64,
    };

    fn pool_method(e: &mut Engine, supplied: bool) -> (u64, u64) {
        jni::start_main(e).unwrap();
        let owner = e.intern_class(super::super::OWNER).unwrap();
        let text: &[u8] = if supplied {
            b"newFixedThreadPool\0(ILjava/util/concurrent/ThreadFactory;)Ljava/util/concurrent/ExecutorService;\0"
        } else {
            b"newFixedThreadPool\0(I)Ljava/util/concurrent/ExecutorService;\0"
        };
        let ptr = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(ptr, text).unwrap();
        e.uc.reg_write(RegisterARM64::X1, owner).unwrap();
        e.uc.reg_write(RegisterARM64::X2, ptr).unwrap();
        e.uc.reg_write(
            RegisterARM64::X3,
            ptr + b"newFixedThreadPool\0".len() as u64,
        )
        .unwrap();
        jni::call(e, 113).unwrap();
        assert_eq!(jni::pending(e), None);
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        (owner, e.reg(0).unwrap())
    }

    fn call(e: &mut Engine, method: (u64, u64), size: i32) -> u64 {
        e.uc.reg_write(RegisterARM64::X1, method.0).unwrap();
        e.uc.reg_write(RegisterARM64::X2, method.1).unwrap();
        e.uc.reg_write(RegisterARM64::X3, u64::from(size as u32))
            .unwrap();
        jni::call(e, 114).unwrap();
        e.reg(0).unwrap()
    }

    #[test]
    fn supplied_factory_is_retained_without_allocating_another_factory() {
        let mut e = Engine::new().unwrap();
        let method = pool_method(&mut e, true);
        let factory = super::super::default_factory(&mut e).unwrap();
        e.uc.reg_write(RegisterARM64::X4, factory).unwrap();
        let id = call(&mut e, method, 7);
        assert_eq!(jni::pending(&e), None);
        let pool = &e.java_instances.values[&id];
        assert_eq!(pool.class, OWNER);
        assert_eq!(
            pool.fields[&(OWNER.into(), "threadFactory".into(), FACTORY.into())],
            Value::Reference(factory)
        );
        for key in ["corePoolSize", "maximumPoolSize"] {
            assert_eq!(
                pool.fields[&(OWNER.into(), key.into(), "I".into())],
                Value::Int(7)
            );
        }
        assert_eq!(
            e.java_instances
                .values
                .values()
                .filter(|o| o.class == super::super::FACTORY)
                .count(),
            1
        );
        let invalid = e.new_string("not a factory").unwrap();
        assert!(matches!(
            fixed(&mut e, 1, Some(invalid)),
            Err(Error::InvalidJavaObject(_))
        ));
    }

    #[test]
    fn explicit_null_factory_respects_constructor_validation_order() {
        let mut e = Engine::new().unwrap();
        let method = pool_method(&mut e, true);
        for (size, expected) in [
            (0, "java/lang/IllegalArgumentException"),
            (3, "java/lang/NullPointerException"),
        ] {
            e.uc.reg_write(RegisterARM64::X4, 0).unwrap();
            assert_eq!(call(&mut e, method, size), 0);
            let exception = jni::pending(&e).unwrap();
            assert_eq!(e.java_instances.values[&exception].class, expected);
            jni::call(&mut e, 17).unwrap();
        }
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|o| matches!(o.class.as_str(), OWNER | super::super::FACTORY)));
    }

    #[test]
    fn fixed_pool_is_running_and_empty_and_has_no_prestarted_workers() {
        let mut e = Engine::new().unwrap();
        let method = pool_method(&mut e, false);
        let id = call(&mut e, method, 3);
        assert_eq!(jni::pending(&e), None);
        let handler = static_reference(&mut e, OWNER, "defaultHandler", HANDLER).unwrap();
        let permission = static_reference(&mut e, OWNER, "shutdownPerm", PERMISSION).unwrap();
        assert_eq!(e.java_instances.values[&handler].class, ABORT);
        assert_eq!(
            e.java_instances.values[&permission].class,
            "java/lang/RuntimePermission"
        );
        assert_eq!(
            e.java_methods.classes["java/util/concurrent/ExecutorService"].state,
            State::Initialized
        );
        let pool = &e.java_instances.values[&id];
        assert_eq!(pool.class, OWNER);
        assert_eq!(pool.construction, Construction::Complete);
        let field =
            |name: &str, ty: &str| pool.fields[&(OWNER.into(), name.into(), ty.into())].clone();
        for name in ["corePoolSize", "maximumPoolSize"] {
            assert_eq!(field(name, "I"), Value::Int(3));
        }
        assert_eq!(field("largestPoolSize", "I"), Value::Int(0));
        assert_eq!(field("completedTaskCount", "J"), Value::Long(0));
        assert_eq!(field("keepAliveTime", "J"), Value::Long(0));
        assert_eq!(field("handler", HANDLER), Value::Reference(handler));
        for (name, ty, class) in [
            (
                "workQueue",
                QUEUE,
                "java/util/concurrent/LinkedBlockingQueue",
            ),
            ("mainLock", LOCK, "java/util/concurrent/locks/ReentrantLock"),
            ("workers", WORKERS, "java/util/HashSet"),
            (
                "termination",
                TERMINATION,
                "java/util/concurrent/locks/AbstractQueuedSynchronizer$ConditionObject",
            ),
            ("threadFactory", FACTORY, super::super::FACTORY),
        ] {
            let Value::Reference(object) = field(name, ty) else {
                panic!()
            };
            assert_eq!(e.java_instances.values[&object].class, class);
        }
        let Value::Reference(ctl) = field("ctl", super::super::ATOMIC) else {
            panic!()
        };
        assert_eq!(
            atomic::access(&mut e, atomic::INTEGER, ctl, None).unwrap(),
            Some(0xe000_0000)
        );
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|v| v.class == "java/util/concurrent/ThreadPoolExecutor$Worker"));
    }

    #[test]
    fn nonpositive_pool_sizes_raise_java_exceptions_without_returning_a_pool() {
        let mut e = Engine::new().unwrap();
        let method = pool_method(&mut e, false);
        for size in [0, -1, i32::MIN] {
            assert_eq!(call(&mut e, method, size), 0);
            let exception = jni::pending(&e).unwrap();
            assert_eq!(
                e.java_instances.values[&exception].class,
                "java/lang/IllegalArgumentException"
            );
            jni::call(&mut e, 17).unwrap();
            assert_eq!(
                constructors::throwable::message(&mut e, exception).unwrap(),
                0
            );
        }
        assert!(!e.java_instances.values.values().any(|v| v.class == OWNER));
    }
}
