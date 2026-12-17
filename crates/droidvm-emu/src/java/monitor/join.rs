//! Android 16 Thread.java:1623–1718. Retain the invocation across guest
//! switches even when the JNI handle is deleted by a different thread.
use super::{enter, inflate, object, publish, word, OWNER};
use crate::{
    java::{thread_current, values::Value},
    jni,
    scheduler::{ResumeGate, Wait},
    Engine, Error,
};

#[derive(Clone, Copy)]
enum Phase {
    Enter(Option<i32>),
    Wait {
        base: i64,
        previous: u32,
        last: i64,
        expired: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) struct Join {
    target: u64,
    lock: u64,
    millis: i64,
    phase: Phase,
}

fn time_ms(e: &Engine) -> Result<i64, Error> {
    Ok(crate::java::system_clock::sample_engine(e, "currentTimeMillis")? as i64)
}

pub(in crate::java) fn start(
    e: &mut Engine,
    target: u64,
    millis: i64,
    nanos: Option<i32>,
) -> Result<(), Error> {
    thread_current::native_peer(e, target)?;
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let Some(&Value::Reference(lock)) = e.java_instances.values[&target].fields.get(&key) else {
        return Err(Error::InvalidJavaObject("missing Thread.lock".into()));
    };
    let id = jni::thin_lock_id(e)?;
    let joins = &mut e.jni_state.monitors.joins;
    if joins.contains_key(&id) {
        return Err(Error::JniContext("nested Thread.join".into()));
    }
    joins
        .try_reserve(1)
        .map_err(|_| Error::Allocation("join continuation".into()))?;
    acquire(
        e,
        id,
        Join {
            target,
            lock,
            millis,
            phase: Phase::Enter(nanos),
        },
        nanos,
    )
}

fn acquire(e: &mut Engine, id: u32, mut join: Join, nanos: Option<i32>) -> Result<(), Error> {
    let lock = join.lock;
    let previous = word(e, lock)?;
    if previous != 0 && previous & OWNER != id {
        inflate(e, lock, previous)?;
        e.jni_state.monitors.joins.insert(id, join);
        return Err(Error::MonitorBlocked(lock));
    }
    // These are Java synchronized blocks, not entries in JNIEnvExt::monitors_.
    let depth = enter(previous, id)?;
    let depth = if nanos.is_some() {
        enter(depth, id)?
    } else {
        depth
    };
    e.jni_state
        .monitors
        .words
        .try_reserve(1)
        .map_err(|_| Error::Allocation("join monitor".into()))?;
    publish(e, lock, depth);
    let result = (|| {
        if let Some(n) = nanos {
            if join.millis < 0 {
                return invalid(e, "timeout value is negative");
            }
            if !(0..=999_999).contains(&n) {
                return invalid(e, "nanosecond timeout value out of range");
            }
            if n >= 500_000 || (n != 0 && join.millis == 0) {
                join.millis = join.millis.wrapping_add(1);
            }
        }
        let base = time_ms(e)?;
        if join.millis < 0 {
            return invalid(e, "timeout value is negative");
        }
        join.phase = Phase::Wait {
            base,
            previous,
            last: base,
            expired: false,
        };
        wait_if_alive(e, join, 0, false)
    })();
    settle(e, id, join, previous, result)
}

fn invalid(e: &mut Engine, msg: &str) -> Result<(), Error> {
    object::raise(e, "java/lang/IllegalArgumentException", msg)
}

fn wait_if_alive(e: &mut Engine, join: Join, elapsed: i64, stalled: bool) -> Result<(), Error> {
    if thread_current::native_peer(e, join.target)? == 0 {
        return Ok(());
    }
    let delay = join.millis.wrapping_sub(elapsed);
    if join.millis != 0 && delay <= 0 {
        return Ok(());
    }
    // A real scheduler deadline cannot advance the frozen guest wall clock.
    // Avoid replaying the same wait indefinitely or synthesizing Java time.
    if stalled {
        return Err(Error::Clock(
            "Thread.join timed wait requires advancing the guest wall clock".into(),
        ));
    }
    object::wait(e, join.lock, delay, 0)
}

fn unlock(e: &mut Engine, lock: u64, previous: u32) -> Result<(), Error> {
    if previous == 0 {
        e.scheduler.poll_timers()?;
        e.scheduler.reserve_wakes(2)?;
        e.scheduler.release_monitor(lock)?;
    }
    publish(e, lock, previous);
    Ok(())
}

fn settle(
    e: &mut Engine,
    id: u32,
    join: Join,
    previous: u32,
    result: Result<(), Error>,
) -> Result<(), Error> {
    if matches!(
        result,
        Err(Error::ObjectWaitBlocked(_) | Error::MonitorBlocked(_))
    ) {
        e.jni_state.monitors.joins.insert(id, join);
    } else {
        unlock(e, join.lock, previous)?;
    }
    result
}

pub(crate) fn resume(e: &mut Engine, lock: u64, timed_out: bool) -> Result<(), Error> {
    let id = jni::thin_lock_id(e)?;
    let Some(mut join) = e.jni_state.monitors.joins.remove(&id) else {
        return object::resume(e, lock);
    };
    if lock != join.lock {
        return Err(Error::JniContext("join lock mismatch".into()));
    }
    match join.phase {
        Phase::Enter(ns) => acquire(e, id, join, ns),
        Phase::Wait {
            base,
            previous,
            last,
            expired,
        } => {
            // The lock may be contended after the timeout. Keep the outcome
            // through any additional monitor acquisition retries.
            let expired = expired || timed_out;
            join.phase = Phase::Wait {
                base,
                previous,
                last,
                expired,
            };
            let result = object::resume(e, lock).and_then(|()| {
                if jni::pending(e).is_some() {
                    return Ok(());
                }
                if join.millis == 0 {
                    return wait_if_alive(e, join, 0, false);
                }
                let now = time_ms(e)?;
                join.phase = Phase::Wait {
                    base,
                    previous,
                    last: now,
                    expired: false,
                };
                wait_if_alive(e, join, now.wrapping_sub(base), expired && now == last)
            });
            settle(e, id, join, previous, result)
        }
    }
}

// The scheduler could not leave the caller. Object.wait has already restored
// the full depth, so only unwind the synchronized block(s) owned by join.
pub(super) fn cancel_wait(e: &mut Engine, lock: u64) -> Result<(), Error> {
    let id = jni::thin_lock_id(e)?;
    if let Some(join) = e.jni_state.monitors.joins.remove(&id) {
        let Phase::Wait { previous, .. } = join.phase else {
            return Err(Error::JniContext("join phase mismatch".into()));
        };
        unlock(e, lock, previous)?;
    }
    Ok(())
}

pub(crate) fn park_entry(
    e: &mut Engine,
    gate: &ResumeGate,
    lock: u64,
    address: u64,
) -> Result<u64, Error> {
    let tid = e.current_tid;
    let result = gate.park(e, Wait::Monitor(lock), address);
    if result.is_err() && e.current_tid == tid && !e.scheduler.is_blocked(tid) {
        let id = jni::thin_lock_id(e)?;
        let joins = &mut e.jni_state.monitors.joins;
        if joins
            .get(&id)
            .is_some_and(|join| matches!(join.phase, Phase::Enter(_)))
        {
            joins.remove(&id);
        }
    }
    result
}
