//! Android 16 `Object.java` lines 353–543 and ART `monitor.cc` lines 828–995.
use super::{inflate, publish, word, OWNER};
use crate::{
    java::{constructors::throwable, Key},
    jni, Engine, Error,
};

pub(super) struct Waiting {
    object: u64,
    depth: u32,
    // None until the thread leaves the wait set. Some(Ok(0)) is a normal wake.
    exception: Option<Result<u64, Error>>,
}

pub(in crate::java) fn declared(e: &Engine, key: &Key) -> Result<bool, Error> {
    if key.is_static
        || key.class != "java/lang/Object"
        || !matches!(
            (key.name.as_str(), key.descriptor.as_str()),
            ("wait", "()V" | "(J)V" | "(JI)V") | ("notify" | "notifyAll", "()V")
        )
    {
        return Ok(false);
    }
    crate::java::bootstrap::validate_object(e)?;
    Ok(true)
}

pub(super) fn raise(e: &mut Engine, class: &str, message: &str) -> Result<(), Error> {
    let text = e.new_string(message)?;
    let object = throwable::from_reference(e, class, text)?;
    jni::raise(e, object)
}

fn not_owner(e: &mut Engine, name: &str) -> Result<(), Error> {
    raise(
        e,
        "java/lang/IllegalMonitorStateException",
        &format!("object not locked by thread before {name}()"),
    )
}

pub(in crate::java) fn notify(e: &mut Engine, object: u64, all: bool) -> Result<(), Error> {
    if word(e, object)? & OWNER != jni::thin_lock_id(e)? {
        let fat = e.jni_state.monitors.inflated.contains_key(&object);
        return not_owner(e, if all && fat { "notifyAll" } else { "notify" });
    }
    e.scheduler.notify_object(object, all)
}

pub(in crate::java) fn wait(e: &mut Engine, object: u64, ms: i64, ns: i32) -> Result<(), Error> {
    let old = word(e, object)?;
    let id = jni::thin_lock_id(e)?;
    if old & OWNER != id {
        return not_owner(e, "wait");
    }
    inflate(e, object, old)?;
    if ms < 0 || !(0..=999_999).contains(&ns) {
        return raise(
            e,
            "java/lang/IllegalArgumentException",
            &format!("timeout arguments out of range: ms={ms} ns={ns}"),
        );
    }
    // Linux ART uses a relative futex deadline. InitTimeSpec caps only seconds.
    let deadline = if ms == 0 && ns == 0 {
        None
    } else {
        let secs = (ms / 1000).min(i64::from(i32::MAX) - 1);
        let nanos = (ms % 1000) * 1_000_000 + i64::from(ns);
        Some(crate::cond_deadline::now()? + crate::cond_deadline::nanoseconds(secs, nanos))
    };
    let waiting = &mut e.jni_state.monitors.waiting;
    if waiting.contains_key(&id) {
        return Err(Error::JniContext("nested Object.wait".into()));
    }
    waiting
        .try_reserve(1)
        .map_err(|_| Error::Allocation("Object.wait record".into()))?;
    e.scheduler.poll_timers()?;
    e.scheduler.reserve_wakes(2)?;
    e.scheduler.release_monitor(object)?;
    waiting.insert(
        id,
        Waiting {
            object,
            depth: old,
            exception: None,
        },
    );
    publish(e, object, 0);
    if jni::take_interrupt(e)? {
        return finish(e, object, id, true);
    }
    if let Some(end) = deadline {
        e.scheduler.arm(e.current_tid, end);
    }
    Err(Error::ObjectWaitBlocked(object))
}

pub(crate) fn park(
    e: &mut Engine,
    gate: &crate::scheduler::ResumeGate,
    object: u64,
    address: u64,
) -> Result<u64, Error> {
    let tid = e.current_tid;
    let result = gate.park(e, crate::scheduler::Wait::Object(object), address);
    if result.is_err() && e.current_tid == tid && !e.scheduler.is_blocked(tid) {
        // The host could not switch away. No guest code has run since the
        // release, so restore ownership and propagate the scheduling error.
        e.scheduler.cancel(tid);
        resume(e, object)?;
        super::join::cancel_wait(e, object)?;
    }
    result
}

pub(crate) fn resume(e: &mut Engine, object: u64) -> Result<(), Error> {
    let id = jni::thin_lock_id(e)?;
    let record = e
        .jni_state
        .monitors
        .waiting
        .get(&id)
        .ok_or_else(|| Error::JniContext("missing Object.wait record".into()))?;
    let depth = record.depth;
    if record.object != object || depth & OWNER != id {
        return Err(Error::JniContext("Object.wait identity mismatch".into()));
    }
    let interrupted = record.exception.is_none() && jni::take_interrupt(e)?;
    finish(e, object, id, interrupted)
}

fn finish(e: &mut Engine, object: u64, id: u32, interrupted: bool) -> Result<(), Error> {
    // ART samples once under wait_mutex_, before reacquiring the object.
    // Even a host error building the throwable must not lose ownership.
    let outcome = if interrupted {
        throwable::from_reference(e, "java/lang/InterruptedException", 0)
    } else {
        Ok(0)
    };
    e.jni_state
        .monitors
        .waiting
        .get_mut(&id)
        .unwrap()
        .exception
        .get_or_insert(outcome);
    if word(e, object)? != 0 {
        return Err(Error::MonitorBlocked(object));
    }
    let record = e.jni_state.monitors.waiting.remove(&id).unwrap();
    publish(e, object, record.depth);
    let exception = record.exception.unwrap()?;
    if exception != 0 {
        jni::raise(e, exception)?;
    }
    Ok(())
}
