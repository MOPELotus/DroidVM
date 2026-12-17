//! JNI attachment of a running pthread to the bootstrap main group.
mod managed;
#[cfg(test)]
mod tests;
use super::{thread_current, thread_group, thread_peer, values::Value};
use crate::{Engine, Error};

pub(crate) fn attach_group(e: &mut Engine, requested: Option<u64>) -> Result<u64, Error> {
    let main = thread_group::main_group(e)?;
    if requested.is_some_and(|group| group != main) {
        return Err(Error::JavaLinkingUnavailable(
            "custom thread group lifecycle".into(),
        ));
    }
    Ok(main)
}

fn reference(e: &Engine, peer: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let key = ("java/lang/Thread".into(), name.into(), ty.into());
    match e.java_instances.values[&peer].fields.get(&key) {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(Error::InvalidJavaObject(format!("missing Thread.{name}"))),
    }
}

pub(crate) enum Attachment {
    Blocked(super::PendingPeer),
    Ready(u64, u64),
}

pub(crate) fn attach_peer(
    e: &mut Engine,
    native: u64,
    group: u64,
    name: Option<&[u16]>,
    daemon: bool,
    resume: Option<super::PendingPeer>,
) -> Result<Attachment, Error> {
    const THREAD: &str = "java/lang/Thread";
    // Capture fresh rollback boundaries on each attempt. A different guest
    // thread can allocate objects and update group counters while we sleep.
    let start = e.objects.clone();
    let counters = e.java_methods.classes[THREAD].fields.clone();
    let group_fields = e
        .java_instances
        .values
        .get(&group)
        .ok_or_else(|| Error::InvalidJavaObject("missing main group".into()))?
        .fields
        .clone();
    let result = (|| {
        let mut pending = if let Some(pending) = resume {
            pending
        } else {
            let (_, priority) = crate::palette::query(e, e.current_tid)?;
            thread_peer::begin(e, native, group, name, priority, daemon)?
        };
        let peer = match thread_peer::finish(e, &mut pending) {
            Err(Error::MonitorBlocked(lock)) => {
                pending.waiting_on = lock;
                return Ok(Attachment::Blocked(pending));
            }
            result => result?,
        };
        e.thread_names.set_art_name(e.current_tid, &peer.units);
        Ok(Attachment::Ready(peer.object, peer.name))
    })();
    match result {
        Ok(outcome) => Ok(outcome),
        // ART consumes a pending constructor exception during Thread::Attach.
        // Its Throwable and any class initialization roots belong to the VM.
        Err(error @ Error::UncaughtJavaException { .. }) => Err(error),
        Err(error) => {
            e.java_methods.classes.get_mut(THREAD).unwrap().fields = counters;
            e.java_instances.values.get_mut(&group).unwrap().fields = group_fields;
            discard_allocations(e, start);
            if let Some(pending) = resume {
                pending.discard(e)?;
            }
            Err(error)
        }
    }
}

fn discard_allocations(e: &mut Engine, mut cursor: crate::ObjectMap) {
    // All allocations on this path have empty guest bodies. Never rewind
    // across an unfamiliar object (e.g. a newly rooted class mirror).
    let end = e.objects.next;
    let start = cursor.clone();
    while cursor.next < end {
        let Ok(id) = cursor.alloc(0) else { return };
        if !e.java_instances.discard_unpublished(id)
            && !e.strings.discard_unpublished_name(id)
            && !e.java_arrays.discard_unpublished_members(id)
        {
            return;
        }
    }
    if cursor.next == end {
        e.objects = start;
    }
}

pub(crate) fn terminate_peer(e: &mut Engine) -> Result<super::monitor::Detach, Error> {
    use super::monitor::{contended, Detach};
    let peer = thread_current::current(e)?;
    let group = reference(e, peer, "group", "Ljava/lang/ThreadGroup;")?;
    let lock = reference(e, peer, "lock", "Ljava/lang/Object;")?;
    // Reserve any inflation before publishing termination. ART acquires
    // the actual lock only after clearing nativePeer.
    // ThreadGroup.threadTerminated synchronizes on the group. Never
    // snapshot membership while another thread owns that monitor.
    let removal = if contended(e, group)? {
        None
    } else {
        contended(e, lock)?;
        e.scheduler.poll_timers()?;
        e.scheduler.reserve_wakes(2)?;
        Some(thread_group::prepare_removal(e, group, peer)?)
    };
    if crate::jni::pending(e).is_some() {
        dispatch_uncaught(e, peer, group)?;
    }
    let Some(removal) = removal else {
        return Ok(Detach::Group(group));
    };
    removal.apply(e)?;
    e.scheduler.release_monitor(group)?;
    let key = ("java/lang/Thread".into(), "nativePeer".into(), "J".into());
    // current() checked the native field and its identity before removal.
    *e.java_instances
        .values
        .get_mut(&peer)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Long(0);
    Ok(Detach::Join(lock))
}

// Thread.java:2430–2443 and ThreadGroup.java:1064–1078. Only the default
// root-group fallback is synchronous and cannot execute an application callback.
fn dispatch_uncaught(e: &mut Engine, peer: u64, group: u64) -> Result<(), Error> {
    const CLASS: &str = "java/lang/Thread";
    const HANDLER: &str = "Ljava/lang/Thread$UncaughtExceptionHandler;";
    let fields = &e.java_methods.classes[CLASS].fields;
    if [
        "uncaughtExceptionPreHandler",
        "defaultUncaughtExceptionHandler",
    ]
    .iter()
    .any(|name| fields.get(&((*name).into(), HANDLER.into())) != Some(&Value::Reference(0)))
        || e.java_instances.values[&peer].fields.get(&(
            CLASS.into(),
            "uncaughtExceptionHandler".into(),
            HANDLER.into(),
        )) != Some(&Value::Reference(0))
    {
        return Err(Error::JavaLinkingUnavailable(
            "uncaught exception handler callback".into(),
        ));
    }
    thread_group::check_uncaught_chain(e, group)?;
    let name = reference(e, peer, "name", "Ljava/lang/String;")?;
    let units = crate::strings::contents(e, name)?;
    let mut prefix = String::from("Exception in thread \"");
    prefix.extend(char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('?')));
    prefix.push_str("\" ");
    crate::jni::dispatch_uncaught(e, prefix)
}
