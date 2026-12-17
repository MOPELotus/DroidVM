//! Android 16 ReentrantReadWriteLock.java:263–271,369–495,559–620,
//! 737–739,809–811,896–898,958–960,1046–1048,1146–1148.
//! The engine executes one method synchronously. It cannot park an AQS node here.
use super::{
    assign, invalid, reference, store, thread_id, Construction, Engine, Error, MemberReference,
    Returned, Value, AQS, COUNTER, KEY, NONFAIR, OWN, SYNC,
};
use crate::java::{
    constructors::throwable::{self, Message},
    fields::{self, Operand},
    thread_current,
};

const THREAD: &str = "java/lang/Thread";
const SHARED: u32 = 1 << 16;
const MAX: u32 = SHARED - 1;

fn state() -> MemberReference {
    MemberReference {
        owner: format!("L{AQS};"),
        name: "state".into(),
        descriptor: "I".into(),
    }
}
pub(super) fn load(e: &mut Engine, id: u64) -> Result<u32, Error> {
    match fields::read_instance(e, AQS, &state(), 0, id)? {
        Operand::Word(n) => Ok(n),
        _ => Err(invalid()),
    }
}
pub(super) fn publish(e: &mut Engine, id: u64, n: u32) -> Result<(), Error> {
    fields::write_instance(e, AQS, "setState", &state(), 0, id, Operand::Word(n))
}

fn count(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), "I".into())))
    {
        Some(&Value::Int(n)) if (0..=65535).contains(&n) => Ok(n),
        _ => Err(invalid()),
    }
}
fn unmatched(e: &mut Engine, read: bool) -> Result<(), Error> {
    let message = if read {
        Message::Text("attempt to unlock read lock, not locked by current thread")
    } else {
        Message::Reference(0)
    };
    Err(Error::UncaughtJavaException {
        object: throwable::construct(e, "java/lang/IllegalMonitorStateException", message)?,
    })
}

fn secondary(e: &mut Engine, id: u64, peer: u64, release: bool) -> Result<(), Error> {
    let key = reference(e, id, SYNC, "readHolds", KEY)?;
    let cached = reference(e, id, SYNC, "cachedHoldCounter", COUNTER)?;
    let tid = thread_id(e, peer)?;
    let hit = cached != 0
        && e.java_instances.values.get(&cached).is_some_and(|obj| {
            obj.fields.get(&(COUNTER.into(), "tid".into(), "J".into())) == Some(&Value::Long(tid))
        });
    let counter = if hit {
        cached
    } else {
        e.thread_local_get(key)?
    };
    let n = count(e, counter, COUNTER, "count")?;
    if release {
        if n <= 1 {
            e.thread_local_remove(key)?;
        }
        if n == 0 {
            return unmatched(e, true);
        }
    } else if !hit {
        store(e, id, SYNC, "cachedHoldCounter", COUNTER, counter)?;
    } else if n == 0 {
        e.thread_local_set(key, counter)?;
    }
    assign(
        e,
        counter,
        COUNTER,
        "count",
        "I",
        Value::Int(if release { n - 1 } else { n + 1 }),
    )
}

fn reader(e: &mut Engine, id: u64, peer: u64, readers: u32, release: bool) -> Result<(), Error> {
    let first = reference(e, id, SYNC, "firstReader", THREAD)?;
    if readers == 0 && !release {
        store(e, id, SYNC, "firstReader", THREAD, peer)?;
        return assign(e, id, SYNC, "firstReaderHoldCount", "I", Value::Int(1));
    }
    if first != peer {
        return secondary(e, id, peer, release);
    }
    let n = count(e, id, SYNC, "firstReaderHoldCount")?;
    if n == 0 || n as u32 > readers {
        return Err(invalid());
    }
    if n == 1 && release {
        // The source clears the peer and leaves the count untouched.
        return store(e, id, SYNC, "firstReader", THREAD, 0);
    }
    assign(
        e,
        id,
        SYNC,
        "firstReaderHoldCount",
        "I",
        Value::Int(if release { n - 1 } else { n + 1 }),
    )
}

pub(super) fn operate(e: &mut Engine, id: u64, read: bool, name: &str) -> Result<Returned, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|obj| obj.class == NONFAIR && obj.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let peer = thread_current::current(e)?;
    let n = load(e, id)?;
    let readers = n >> 16;
    let writers = n & MAX;
    let owner = reference(e, id, OWN, "exclusiveOwnerThread", THREAD)?;
    if (owner == 0) != (writers == 0) {
        return Err(invalid());
    }
    let release = name == "unlock";
    if !release {
        let conflict = if read {
            writers != 0 && owner != peer
        } else {
            n != 0 && owner != peer
        };
        if conflict {
            if name == "tryLock" {
                return Ok(Returned::Word(0));
            }
            return Err(Error::JavaLinkingUnavailable(
                "contended read/write lock requires a resumable AQS queue".into(),
            ));
        }
        if (if read { readers } else { writers }) == MAX {
            return Err(Error::UncaughtJavaException {
                object: throwable::construct(
                    e,
                    "java/lang/Error",
                    Message::Text("Maximum lock count exceeded"),
                )?,
            });
        }
    }
    if read {
        reader(e, id, peer, readers, release)?;
    } else if release {
        if owner != peer {
            unmatched(e, false)?;
        }
        if writers == 1 {
            store(e, id, OWN, "exclusiveOwnerThread", THREAD, 0)?;
        }
    }
    let step = if read { SHARED } else { 1 };
    publish(
        e,
        id,
        if release {
            n.checked_sub(step).ok_or_else(invalid)?
        } else {
            n + step
        },
    )?;
    if !read && !release && writers == 0 {
        store(e, id, OWN, "exclusiveOwnerThread", THREAD, peer)?;
    }
    Ok(if name == "tryLock" {
        Returned::Word(1)
    } else {
        Returned::Void
    })
}
