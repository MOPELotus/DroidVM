//! Android 16 Thread.java:317,1248–1318 and ART `java_lang_Thread.cc`.
use super::{bootstrap::shapes::Initializer, instances::Construction, values::Value};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/lang/Thread";
const METHODS: [(&str, &str, u32); 13] = [
    ("start", "()V", 0x20001),
    ("run", "()V", 1),
    ("currentThread", "()Ljava/lang/Thread;", 0x109),
    ("interrupted", "()Z", 0x109),
    ("isInterrupted", "()Z", 0x101),
    ("interrupt", "()V", 1),
    ("isAlive", "()Z", 0x11),
    ("getStackTrace", "()[Ljava/lang/StackTraceElement;", 1),
    ("join", "()V", 0x11),
    ("join", "(J)V", 0x11),
    ("join", "(JI)V", 0x11),
    (
        "getDefaultUncaughtExceptionHandler",
        "()Ljava/lang/Thread$UncaughtExceptionHandler;",
        9,
    ),
    (
        "setDefaultUncaughtExceptionHandler",
        "(Ljava/lang/Thread$UncaughtExceptionHandler;)V",
        9,
    ),
];

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}

pub(super) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let Some((_, _, flags)) = METHODS.iter().find(|(n, d, f)| {
        owner == OWNER && *n == name && *d == descriptor && (*f & 8 != 0) == is_static
    }) else {
        return Ok(false);
    };
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.definition.name != "Ljava/lang/Thread;"
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(Initializer::Thread)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == descriptor
                && m.access_flags == *flags
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Thread method declaration".into(),
        ));
    }
    Ok(true)
}

pub(super) fn stack_trace(e: &mut Engine, receiver: u64) -> Result<u64, Error> {
    if current(e)? != receiver {
        return Err(Error::JavaLinkingUnavailable(
            "getStackTrace for a non-current Thread".into(),
        ));
    }
    super::constructors::throwable::current_thread_trace(e)
}

pub(super) fn current(e: &Engine) -> Result<u64, Error> {
    let (peer, native) = crate::jni::current_peer(e)?;
    let field = (OWNER.into(), "nativePeer".into(), "J".into());
    if !e.java_instances.values.get(&peer).is_some_and(|instance| {
        instance.constructed_owners.contains(OWNER)
            && instance.construction == Construction::Complete
            && instance.fields.get(&field) == Some(&Value::Long(native as i64))
    }) {
        return Err(Error::InvalidJavaObject(
            "Java thread has no matching ART peer".into(),
        ));
    }
    Ok(peer)
}

// Subclasses inherit the private ART peer fields from Thread.
pub(super) fn status(e: &mut Engine, peer: u64, set: bool) -> Result<bool, Error> {
    let native = native_peer(e, peer)?;
    let instance = &e.java_instances.values[&peer];
    let field = |name: &str, ty: &str| instance.fields.get(&(OWNER.into(), name.into(), ty.into()));
    if set && current(e)? != peer {
        let Some(&Value::Reference(lock)) = field("blockerLock", "Ljava/lang/Object;") else {
            return Err(Error::InvalidJavaObject(
                "missing Thread.blockerLock".into(),
            ));
        };
        super::monitor::check_synchronized(e, lock)?;
        if field("blocker", "Lsun/nio/ch/Interruptible;") != Some(&Value::Reference(0)) {
            return Err(Error::JavaLinkingUnavailable(
                "Thread I/O blocker callback".into(),
            ));
        }
    }
    crate::jni::interrupt_status(e, peer, native as u64, set)
}

// Android 16 Thread.java:1365 reads the volatile field, including after detach.
pub(super) fn native_peer(e: &Engine, peer: u64) -> Result<i64, Error> {
    let instance = e
        .java_instances
        .values
        .get(&peer)
        .filter(|v| {
            v.constructed_owners.contains(OWNER) && v.construction == Construction::Complete
        })
        .ok_or_else(|| Error::InvalidJavaObject("expected complete Thread receiver".into()))?;
    let field = |name: &str, ty: &str| instance.fields.get(&(OWNER.into(), name.into(), ty.into()));
    let Some(&Value::Long(native)) = field("nativePeer", "J") else {
        return Err(Error::InvalidJavaObject("missing Thread.nativePeer".into()));
    };
    Ok(native)
}

#[test]
fn current_stack_trace_keeps_throwable_frames_and_rejects_other_threads() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let peer = current(&e).unwrap();
    let empty = stack_trace(&mut e, peer).unwrap();
    assert_eq!(super::arrays::length(&e, empty).unwrap(), 0);
    let method = super::Key {
        class: "java/lang/Throwable".into(),
        name: "getMessage".into(),
        descriptor: "()Ljava/lang/String;".into(),
        is_static: false,
    };
    e.java_methods.frames.push((method, 0));
    let snapshot = stack_trace(&mut e, peer).unwrap();
    assert_eq!(super::arrays::length(&e, snapshot).unwrap(), 1);
    assert_ne!(super::arrays::get_reference(&e, snapshot, 0).unwrap(), 0);
    assert_eq!(e.java_methods.frames.len(), 1);
    assert!(matches!(
        stack_trace(&mut e, peer + 1),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}
