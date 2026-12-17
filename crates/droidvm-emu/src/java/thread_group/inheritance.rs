//! Android 16 Thread.java:557–585,811–818,1831–1843.
//! A Java child inherits the parent loader and receives its own `AccessControlContext`.
use crate::java::{
    access_controller, assignability, constructors::assign, instances::Construction, values::Value,
};
use crate::{Engine, Error};

const THREAD: &str = "java/lang/Thread";
const LOADER: &str = "Ljava/lang/ClassLoader;";
const CONTEXT: &str = "Ljava/security/AccessControlContext;";
const MAP: &str = "Ljava/lang/ThreadLocal$ThreadLocalMap;";

fn reference(e: &Engine, parent: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let obj = e
        .java_instances
        .values
        .get(&parent)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| Error::InvalidJavaObject("missing thread parent".into()))?;
    if obj.class != THREAD {
        return Err(Error::JavaLinkingUnavailable(
            "virtual parent Thread.getContextClassLoader()".into(),
        ));
    }
    match obj.fields.get(&(THREAD.into(), name.into(), ty.into())) {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(Error::InvalidJavaField(format!("Thread.{name}"))),
    }
}

pub(in crate::java) fn init2(e: &mut Engine, child: u64, parent: u64) -> Result<(), Error> {
    let loader = reference(e, parent, "contextClassLoader", LOADER)?;
    if loader != 0 && !assignability::reference(e, loader, LOADER)? {
        return Err(Error::InvalidJavaObject(
            "invalid thread context loader".into(),
        ));
    }
    assign(
        e,
        child,
        THREAD,
        "contextClassLoader",
        LOADER,
        Value::Reference(loader),
    )?;
    let context = access_controller::get_context(e)?;
    assign(
        e,
        child,
        THREAD,
        "inheritedAccessControlContext",
        CONTEXT,
        Value::Reference(context),
    )?;
    // ThreadLocal.java:275–277,400–421 requires a fresh map, including
    // virtual childValue callbacks. Never alias a parent's non-null map.
    if reference(e, parent, "inheritableThreadLocals", MAP)? != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "ThreadLocal.createInheritedMap".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{instances, monitor, thread_group};
    #[test]
    fn java_constructor_reservation_does_not_publish_or_leave_a_jni_exception() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let group = thread_group::main_group(&mut e).unwrap();
        thread_group::reserve_child(&mut e, group).unwrap();
        assert_eq!(thread_group::count(&mut e, group, "nthreads").unwrap(), 1);
        assert_eq!(
            thread_group::count(&mut e, group, thread_group::UNSTARTED).unwrap(),
            1
        );
        thread_group::cancel_reservation(&mut e, group).unwrap();
        assign(
            &mut e,
            group,
            thread_group::OWNER,
            "destroyed",
            "Z",
            Value::Boolean(true),
        )
        .unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            thread_group::reserve_child(&mut e, group)
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalThreadStateException"
        );
        assert_eq!(crate::jni::pending(&e), None);
        assert_eq!(
            thread_group::count(&mut e, group, thread_group::UNSTARTED).unwrap(),
            0
        );
        assert!(monitor::unlocked(&e, group).unwrap());
    }

    #[test]
    fn java_child_has_a_fresh_context_and_never_shares_the_parent_thread_locals() {
        let mut e = Engine::new().unwrap();
        let parent = crate::jni::start_main(&mut e).unwrap();
        let loader = e.boot_class_loader().unwrap();
        assign(
            &mut e,
            parent,
            THREAD,
            "contextClassLoader",
            LOADER,
            Value::Reference(loader),
        )
        .unwrap();
        let child = instances::allocate(&mut e, THREAD, "Ljava/lang/Thread;").unwrap();
        thread_group::init2(&mut e, child, parent).unwrap();
        let fields = &e.java_instances.values[&child].fields;
        let Value::Reference(ctx) = fields[&(
            THREAD.into(),
            "inheritedAccessControlContext".into(),
            CONTEXT.into(),
        )] else {
            panic!()
        };
        assert_ne!(
            ctx,
            reference(&e, parent, "inheritedAccessControlContext", CONTEXT).unwrap()
        );
        assert_eq!(
            e.java_instances.values[&ctx].class,
            "java/security/AccessControlContext"
        );
        assert_eq!(
            fields[&(THREAD.into(), "contextClassLoader".into(), LOADER.into())],
            Value::Reference(loader)
        );
        let key = e.new_thread_local().unwrap();
        e.thread_local_set(key, ctx).unwrap();
        let locals = reference(&e, parent, "threadLocals", MAP).unwrap();
        assign(
            &mut e,
            parent,
            THREAD,
            "inheritableThreadLocals",
            MAP,
            Value::Reference(locals),
        )
        .unwrap();
        let next = instances::allocate(&mut e, THREAD, "Ljava/lang/Thread;").unwrap();
        assert!(
            matches!(init2(&mut e,next,parent),Err(Error::JavaLinkingUnavailable(ref reason)) if reason.contains("createInheritedMap"))
        );
        assert_eq!(
            e.java_instances.values[&next].fields
                [&(THREAD.into(), "inheritableThreadLocals".into(), MAP.into())],
            Value::Reference(0)
        );
    }
}
