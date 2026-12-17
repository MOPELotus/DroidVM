//! Android 16 Executors.java:181–203,706–712,791–803. The cleaner captures
//! the underlying pool so that its action does not retain the wrapper.
use super::{assign, construct, pool, Engine, Error, Value};
use crate::java::{assignability, classes, instances::Construction};

const BASE: &str = "java/util/concurrent/Executors$DelegatedExecutorService";
const WRAPPER: &str = "java/util/concurrent/Executors$AutoShutdownDelegatedExecutorService";
const ACTION: &str = "java/util/concurrent/Executors$$VmShutdown";
const SERVICE: &str = "Ljava/util/concurrent/ExecutorService;";
const CLEANABLE: &str = "Ljava/lang/ref/Cleaner$Cleanable;";

pub(super) fn create(e: &mut Engine, factory: u64) -> Result<u64, Error> {
    if factory != 0
        && (!assignability::reference(e, factory, "Ljava/util/concurrent/ThreadFactory;")?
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
    classes::initialize_engine(e, WRAPPER, e.current_tid)?;
    let pool = pool::fixed(e, 1, Some(factory))?;
    construct(e, &[BASE, WRAPPER], |e, id, owner| {
        if owner == BASE {
            return assign(e, id, BASE, "e", SERVICE, Value::Reference(pool));
        }
        let action = construct(e, &[ACTION], |e, id, owner| {
            assign(e, id, owner, "executor", SERVICE, Value::Reference(pool))
        })?;
        let cleaner = e.system_cleaner()?;
        let entry = e.register_system_cleaner(cleaner, id, action)?;
        assign(
            e,
            id,
            owner,
            "cleanable",
            CLEANABLE,
            Value::Reference(entry),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bytecode::Register, constructors::throwable};
    const METHOD: &str = "newSingleThreadExecutor";
    const REF: &str = "java/lang/ref/Reference";
    const ENTRY: &str = "jdk/internal/ref/CleanerImpl$PhantomCleanableRef";

    fn field(e: &Engine, id: u64, owner: &str, name: &str, descriptor: &str) -> u64 {
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.construction, Construction::Complete);
        let Value::Reference(reference) =
            obj.fields[&(owner.into(), name.into(), descriptor.into())]
        else {
            panic!()
        };
        assert_ne!(reference, 0);
        reference
    }

    fn fixture() -> Engine {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let tid = e.current_tid;
        classes::initialize_engine(&mut e, super::super::OWNER, tid).unwrap();
        e
    }

    #[test]
    fn cleaner_watches_the_wrapper_and_captures_only_its_independent_pool() {
        let mut e = fixture();
        let explicit = super::super::default_factory(&mut e).unwrap();
        let mut distinct = std::collections::HashSet::new();
        for args in [vec![], vec![Register::Reference(explicit)]] {
            let service = super::super::invoke(&mut e, METHOD, &args).unwrap();
            assert!(assignability::reference(&mut e, service, SERVICE).unwrap());
            assert!(!assignability::reference(
                &mut e,
                service,
                "Ljava/util/concurrent/ThreadPoolExecutor;"
            )
            .unwrap());
            let pool = field(&e, service, BASE, "e", SERVICE);
            let factory = field(
                &e,
                pool,
                pool::OWNER,
                "threadFactory",
                "Ljava/util/concurrent/ThreadFactory;",
            );
            assert_eq!(factory == explicit, !args.is_empty());
            for name in ["corePoolSize", "maximumPoolSize"] {
                assert_eq!(
                    e.java_instances.values[&pool].fields
                        [&(pool::OWNER.into(), name.into(), "I".into())],
                    Value::Int(1)
                );
            }
            let registration = field(&e, service, WRAPPER, "cleanable", CLEANABLE);
            assert_eq!(
                field(&e, registration, REF, "referent", "Ljava/lang/Object;"),
                service
            );
            let action = field(&e, registration, ENTRY, "action", "Ljava/lang/Runnable;");
            assert_eq!(field(&e, action, ACTION, "executor", SERVICE), pool);
            for id in [service, pool, factory, registration, action] {
                assert!(distinct.insert(id));
            }
        }
    }

    #[test]
    fn null_factory_raises_without_registering_a_cleanup_or_creating_a_service() {
        let mut e = fixture();
        for arg in [Register::Reference(0), Register::Word(0)] {
            let Err(Error::UncaughtJavaException { object }) =
                super::super::invoke(&mut e, METHOD, &[arg])
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
            assert_eq!(throwable::message(&mut e, object).unwrap(), 0);
        }
        let other = e.new_string("invalid").unwrap();
        assert!(matches!(
            create(&mut e, other),
            Err(Error::InvalidJavaObject(_))
        ));
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|v| matches!(v.class.as_str(), WRAPPER | ACTION | pool::OWNER | ENTRY)));
    }
}
