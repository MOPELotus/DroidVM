//! Android 16 ART `runtime/lock_word.h`, `jni/jni_internal.cc` and `Thread::Destroy`.
//! JNI and DEX share the lock word but keep independent acquisition records.
mod dex;
pub(super) use dex::{synchronized, DexLocks};
pub(crate) mod join;
pub(crate) mod object;
use super::values::Value;
use crate::{jni, Engine, Error};
use std::collections::HashMap;

const OWNER: u32 = 0xffff;
const REENTRY: u32 = 1 << 16;
const MAX_REENTRY: u32 = 0xfff << 16;

#[derive(Default)]
pub(crate) struct Store {
    // Keep the object identity alive independently of JNI handle lifetime.
    // Owner and recursion remain separate from the published fat lock ID.
    words: HashMap<u64, u32>,
    inflated: HashMap<u64, u32>,
    // JNIEnvExt::monitors_ contains one root per entry, including recursion.
    roots: HashMap<u32, Vec<u64>>,
    // ART thread ID -> monitor identity and complete pre-wait lock depth.
    waiting: HashMap<u32, object::Waiting>,
    joins: HashMap<u32, join::Join>,
}

fn key() -> (String, String, String) {
    (
        "java/lang/Object".into(),
        "shadow$_monitor_".into(),
        "I".into(),
    )
}

#[cfg(test)]
pub(super) fn unlocked(e: &Engine, object: u64) -> Result<bool, Error> {
    Ok(word(e, object)? == 0)
}

fn word(e: &Engine, object: u64) -> Result<u32, Error> {
    if object == 0 {
        return Err(Error::GuestAbort("null JNI monitor".into()));
    }
    if !super::is_reference_or_null(e, object) {
        return Err(Error::InvalidJavaObject("unknown monitor object".into()));
    }
    let expected = e
        .jni_state
        .monitors
        .words
        .get(&object)
        .copied()
        .unwrap_or(0);
    // Strings, arrays and mirrors use separate stores without instance fields.
    if let Some(instance) = e.java_instances.values.get(&object) {
        let visible = e
            .jni_state
            .monitors
            .inflated
            .get(&object)
            .copied()
            .unwrap_or(expected);
        if instance.fields.get(&key()) != Some(&Value::Int(visible as i32)) {
            return Err(Error::JavaLinkingUnavailable(
                "untracked ART lock word".into(),
            ));
        }
    }
    Ok(expected)
}

fn publish(e: &mut Engine, object: u64, value: u32) {
    let visible = e
        .jni_state
        .monitors
        .inflated
        .get(&object)
        .copied()
        .unwrap_or(value);
    if let Some(instance) = e.java_instances.values.get_mut(&object) {
        *instance
            .fields
            .get_mut(&key())
            .expect("validated lock word") = Value::Int(visible as i32);
    }
    let words = &mut e.jni_state.monitors.words;
    if value == 0 {
        words.remove(&object);
    } else {
        words.insert(object, value);
    }
}

// ThreadGroup updates execute synchronously. A foreign owner must block
// entry, while the owner can enter and leave without changing final depth.
pub(super) fn check_synchronized(e: &Engine, object: u64) -> Result<(), Error> {
    let old = word(e, object)?;
    if old != 0 {
        enter(old, jni::thin_lock_id(e)?)?;
    }
    Ok(())
}

fn enter(old: u32, id: u32) -> Result<u32, Error> {
    if old == 0 {
        return Ok(id);
    }
    if old & OWNER != id || old & MAX_REENTRY == MAX_REENTRY {
        return Err(Error::JavaLinkingUnavailable(
            "monitor inflation required".into(),
        ));
    }
    Ok(old + REENTRY)
}

// Use slot zero of each logical 4 KiB chunk in the arm64 release pool.
// Sparse IDs avoid assuming sizeof(Monitor) for a specific ART build.
// No heap trim yet, so unlocked inflated objects retain their IDs.
fn inflate(e: &mut Engine, object: u64, old: u32) -> Result<(), Error> {
    let pool = &mut e.jni_state.monitors.inflated;
    if pool.contains_key(&object) {
        return Ok(());
    }
    let mut chunk = pool.len();
    let mut list = 0;
    while list < 8 && chunk >= (256 << list) {
        chunk -= 256 << list;
        list += 1;
    }
    if list == 8 {
        return Err(Error::Allocation("monitor chunk limit".into()));
    }
    let id = (list * 32768 + chunk) * (4096 / 8);
    pool.try_reserve(1)
        .map_err(|_| Error::Allocation("monitor pool".into()))?;
    pool.insert(object, (1 << 30) | id as u32);
    publish(e, object, old);
    Ok(())
}

fn release_waiters(scheduler: &mut crate::scheduler::Ready, object: u64) -> Result<(), Error> {
    scheduler.poll_timers()?;
    scheduler.reserve_wakes(2)?;
    scheduler.release_monitor(object)
}

pub(crate) fn call(e: &mut Engine, slot: u32, object: u64) -> Result<(), Error> {
    let old = word(e, object)?;
    let id = jni::thin_lock_id(e)?;
    if slot == 217 && old != 0 && old & OWNER != id {
        inflate(e, object, old)?;
        return Err(Error::MonitorBlocked(object));
    }
    let next = if slot == 217 {
        let store = &mut e.jni_state.monitors;
        let roots = store.roots.entry(id).or_default();
        if roots.len() >= 4096 {
            return Err(Error::GuestAbort(
                "JNI monitor reference table overflow".into(),
            ));
        }
        let next = enter(old, id)?;
        roots
            .try_reserve(1)
            .map_err(|_| Error::Allocation("JNI monitor roots".into()))?;
        if old == 0 {
            store
                .words
                .try_reserve(1)
                .map_err(|_| Error::Allocation("JNI monitor registry".into()))?;
        }
        roots.push(object);
        next
    } else if old & OWNER != id {
        return failed_unlock(e, object, old & OWNER, id);
    } else {
        let roots = e
            .jni_state
            .monitors
            .roots
            .get_mut(&id)
            .ok_or_else(|| Error::JniContext("missing JNI monitor table".into()))?;
        let index = roots
            .iter()
            .rposition(|&entry| entry == object)
            .ok_or_else(|| Error::JniContext("missing JNI monitor entry".into()))?;
        if old == id {
            // Dequeue can allocate. Preserve the root on failure.
            release_waiters(&mut e.scheduler, object)?;
        }
        roots.remove(index);
        exit(old, id)
    };
    publish(e, object, next);
    e.set_ret(if jni::pending(e).is_some() {
        u64::from(u32::MAX)
    } else {
        0
    })
}

// ART Monitor::FailedUnlock receives a null Monitor* for a thin lock.
// Its second owner lookup therefore reports the apparent loss of ownership.
fn failed_unlock(e: &mut Engine, object: u64, owner: u32, id: u32) -> Result<(), Error> {
    let ty = if let Some(name) = super::types::mirror_name(e, object) {
        let target = if name.starts_with('[') {
            super::types::pretty_reference(name)?
        } else {
            name.replace('/', ".")
        };
        format!("java.lang.Class<{target}>")
    } else {
        super::types::pretty_reference(&super::assignability::reference_descriptor(e, object)?)?
    };
    let mut text = Vec::new();
    if owner == 0 {
        text.extend(
            format!("unlock of unowned monitor on object of type '{ty}' on thread '")
                .encode_utf16(),
        );
    } else {
        text.extend("unlock of monitor owned by '".encode_utf16());
        text.extend(jni::monitor_thread(e, owner)?);
        if e.jni_state.monitors.inflated.contains_key(&object) {
            text.extend(format!("' on object of type '{ty}' on thread '").encode_utf16());
        } else {
            text.extend(format!("' on object of type '{ty}' (where now the monitor appears unowned) on thread '").encode_utf16());
        }
    }
    text.extend(jni::monitor_thread(e, id)?);
    // The stable inflated-owner branch in ART omits the closing quote.
    if owner == 0 || !e.jni_state.monitors.inflated.contains_key(&object) {
        text.push(u16::from(b'\''));
    }
    let message = e.new_utf16_string(&text)?;
    let exception = super::constructors::throwable::from_reference(
        e,
        "java/lang/IllegalMonitorStateException",
        message,
    )?;
    jni::raise(e, exception)?;
    e.set_ret(u64::from(u32::MAX))
}

fn exit(old: u32, id: u32) -> u32 {
    if old == id {
        0
    } else {
        old - REENTRY
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Detach {
    Group(u64),
    Join(u64),
}

pub(crate) fn contended(e: &mut Engine, lock: u64) -> Result<bool, Error> {
    let old = word(e, lock)?;
    if old != 0 {
        inflate(e, lock, old)?;
    }
    Ok(old != 0)
}

// Uncontended boot monitors have no scheduling point between entry and exit.
// Publish the shared state under the lock, then notify before releasing it.
pub(super) fn synchronized_notify_all(
    e: &mut Engine,
    lock: u64,
    body: impl FnOnce(&mut Engine) -> Result<(), Error>,
) -> Result<(), Error> {
    if lock == 0
        || (!e.java_instances.values.contains_key(&lock)
            && super::arrays::descriptor(e, lock).is_none())
    {
        return Err(Error::InvalidJavaObject("missing boot monitor".into()));
    }
    let old = word(e, lock)?;
    let entered = enter(old, jni::thin_lock_id(e)?)?;
    e.scheduler.poll_timers()?;
    e.scheduler.reserve_wakes(2)?;
    publish(e, lock, entered);
    let result = body(e);
    if result.is_ok() {
        e.scheduler.mark_notified(lock, true);
    }
    publish(e, lock, old);
    if old == 0 {
        e.scheduler.release_monitor(lock)?;
    }
    result
}

// Thread::Destroy only holds Thread.lock for notifyAll. No cooperative
// switch can observe the interval between successful entry and release.
pub(crate) fn notify_joiners(e: &mut Engine, lock: u64) -> Result<(), Error> {
    if word(e, lock)? != 0 {
        return Err(Error::MonitorBlocked(lock));
    }
    e.scheduler.poll_timers()?;
    e.scheduler.reserve_wakes(2)?;
    e.scheduler.mark_notified(lock, true);
    e.scheduler.release_monitor(lock)
}

pub(crate) fn detach(e: &mut Engine, managed: bool) -> Result<Option<Detach>, Error> {
    let id = jni::thin_lock_id(e)?;
    let mut released = Vec::new();
    let held = e.jni_state.monitors.roots.get(&id);
    // Reserve for the implicit join notification as well as explicit roots
    // before removing any members or publishing any changes to ownership.
    e.scheduler.poll_timers()?;
    e.scheduler
        .reserve_wakes((held.map_or(0, Vec::len) + usize::from(managed)) * 2)?;
    if let Some(entries) = held {
        released
            .try_reserve(entries.len())
            .map_err(|_| Error::Allocation("monitor release log".into()))?;
        for &object in entries {
            if word(e, object)? & OWNER != id {
                return Err(Error::JniContext("JNI monitor owner changed".into()));
            }
        }
    }
    // Visit roots in insertion order. No scheduling or callbacks occur here.
    let entries = e.jni_state.monitors.roots.remove(&id).unwrap_or_default();
    for &object in &entries {
        let old = e.jni_state.monitors.words[&object];
        if old == id {
            released.push(object);
        }
        publish(e, object, exit(old, id));
    }
    let lock = if managed {
        match super::terminate_peer(e) {
            Ok(lock) => Some(lock),
            Err(error) => {
                for &object in &entries {
                    let old = e
                        .jni_state
                        .monitors
                        .words
                        .get(&object)
                        .copied()
                        .unwrap_or(0);
                    publish(e, object, if old == 0 { id } else { old + REENTRY });
                }
                e.jni_state.monitors.roots.insert(id, entries);
                return Err(error);
            }
        }
    } else {
        None
    };
    // Wake only after cleanup succeeds, in the order of the final exits.
    for object in released {
        e.scheduler.release_monitor(object)?;
    }
    Ok(lock)
}

#[test]
fn notify_all_restores_array_monitor_depth_after_nested_failure() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let cache =
        super::arrays::allocate(&mut e, "java/lang/Object", "[Ljava/lang/Object;", 1).unwrap();
    let tid = jni::thin_lock_id(&e).unwrap();
    synchronized_notify_all(&mut e, cache, |e| {
        assert_eq!(word(e, cache)?, tid);
        let result = synchronized_notify_all(e, cache, |e| {
            assert_eq!(word(e, cache)?, tid | REENTRY);
            Err(Error::JavaLinkingUnavailable("test failure".into()))
        });
        assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
        assert_eq!(word(e, cache)?, tid);
        Ok(())
    })
    .unwrap();
    assert!(unlocked(&e, cache).unwrap());
    for invalid in [0, u64::MAX] {
        assert!(matches!(
            synchronized_notify_all(&mut e, invalid, |_| panic!()),
            Err(Error::InvalidJavaObject(_))
        ));
    }
}
