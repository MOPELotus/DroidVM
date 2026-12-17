//! Android 16 Thread.java:1055–1102 and ART runtime/thread.cc:900–906.
use super::{
    constructors::throwable, instances::Construction, monitor, thread_current, thread_group,
    values::Value,
};
use crate::{Engine, Error};

const THREAD: &str = "java/lang/Thread";

pub(super) fn start(e: &mut Engine, peer: u64) -> Result<(), Error> {
    if !thread_current::declared(e, THREAD, "start", "()V", false)? {
        return Err(Error::InvalidJavaMethod("missing Thread.start".into()));
    }
    monitor::synchronized(e, peer, |e| start_locked(e, peer))
}

fn start_locked(e: &mut Engine, peer: u64) -> Result<(), Error> {
    let instance = e
        .java_instances
        .values
        .get(&peer)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| Error::InvalidJavaObject("expected a fully constructed Thread".into()))?;
    // Thread subclasses can shadow these fields. The framework body uses
    // only fields declared by java.lang.Thread.
    let field = |name: &str, ty: &str| {
        instance
            .fields
            .get(&(THREAD.into(), name.into(), ty.into()))
    };
    let (Some(&Value::Boolean(started)), Some(&Value::Long(native))) =
        (field("started", "Z"), field("nativePeer", "J"))
    else {
        return Err(Error::InvalidJavaField("Thread.start state".into()));
    };
    // ART expects nativePeer == 0 before publishing a new peer. Include
    // existing runtime attachments in the guard against duplicate starts.
    if started || native != 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/IllegalThreadStateException", 0)?,
        });
    }
    let (Some(&Value::Reference(group)), Some(&Value::Long(stack)), Some(&Value::Boolean(daemon))) = (
        field("group", "Ljava/lang/ThreadGroup;"),
        field("stackSize", "J"),
        field("daemon", "Z"),
    ) else {
        return Err(Error::InvalidJavaField("Thread.start arguments".into()));
    };
    thread_group::add_child(e, group, peer)?;
    // started is already false under the peer monitor. The finally block
    // ignores Java throwables from rollback and preserves the creation error.
    if let Err(error) = crate::pthread::managed::create(e, peer, stack as u64, daemon) {
        match thread_group::thread_start_failed(e, group, peer) {
            Ok(()) | Err(Error::UncaughtJavaException { .. }) => return Err(error),
            Err(internal) => return Err(internal),
        }
    }
    super::constructors::assign(e, peer, THREAD, "started", "Z", Value::Boolean(true))
}
