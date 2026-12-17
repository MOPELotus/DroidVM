//! Android 16 ReentrantReadWriteLock.java:216–341,680–698,713–725,927–939;
//! ReadWriteLock.java:124–131. Both bridge methods return the same persistent views.
mod state;
#[cfg(test)]
mod tests;
use super::reentrant_lock;
use crate::java::{
    bytecode::{Register, Returned},
    constructors::{assign, class_value::construct},
    instances::Construction,
    thread_local,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = "java/util/concurrent/locks/ReentrantReadWriteLock";
const INTERFACE: &str = "java/util/concurrent/locks/ReadWriteLock";
const LOCK: &str = "java/util/concurrent/locks/Lock";
const READ: &str = "java/util/concurrent/locks/ReentrantReadWriteLock$ReadLock";
const WRITE: &str = "java/util/concurrent/locks/ReentrantReadWriteLock$WriteLock";
const SYNC: &str = "java/util/concurrent/locks/ReentrantReadWriteLock$Sync";
const NONFAIR: &str = "java/util/concurrent/locks/ReentrantReadWriteLock$NonfairSync";
const OWN: &str = "java/util/concurrent/locks/AbstractOwnableSynchronizer";
const AQS: &str = "java/util/concurrent/locks/AbstractQueuedSynchronizer";
const LOCAL: &str = "java/lang/ThreadLocal";
pub(in crate::java) const KEY: &str =
    "java/util/concurrent/locks/ReentrantReadWriteLock$Sync$ThreadLocalHoldCounter";
const COUNTER: &str = "java/util/concurrent/locks/ReentrantReadWriteLock$Sync$HoldCounter";
const RETURN_LOCK: &str = "()Ljava/util/concurrent/locks/Lock;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid ReentrantReadWriteLock state".into())
}

fn store(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
    value: u64,
) -> Result<(), Error> {
    assign(
        e,
        id,
        owner,
        name,
        &format!("L{ty};"),
        Value::Reference(value),
    )
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let object = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(value)) =
        object
            .fields
            .get(&(owner.into(), name.into(), format!("L{ty};")))
    else {
        return Err(invalid());
    };
    Ok(value)
}

pub(in crate::java) fn initialize(e: &mut Engine, id: u64) -> Result<(), Error> {
    let sync = construct(e, &[OWN, AQS, SYNC, NONFAIR], |e, s, owner| {
        if owner == SYNC {
            let key = construct(e, &[LOCAL, KEY], |e, key, c| {
                if c == LOCAL {
                    thread_local::initialize_key(e, key)
                } else {
                    Ok(())
                }
            })?;
            store(e, s, SYNC, "readHolds", KEY, key)?;
            let count = state::load(e, s)?;
            state::publish(e, s, count)?;
        }
        Ok(())
    })?;
    store(e, id, OWNER, "sync", SYNC, sync)?;
    for (name, c) in [("readerLock", READ), ("writerLock", WRITE)] {
        let lock = construct(e, &[c], |e, view, owner| {
            store(e, view, owner, "sync", SYNC, sync)
        })?;
        store(e, id, OWNER, name, c, lock)?;
    }
    Ok(())
}

// LockSupport.java:456–458 calls final Thread.threadId().
fn thread_id(e: &Engine, peer: u64) -> Result<i64, Error> {
    match e.java_instances.values.get(&peer).and_then(|v| {
        v.fields
            .get(&("java/lang/Thread".into(), "tid".into(), "J".into()))
    }) {
        Some(&Value::Long(tid)) if tid > 0 => Ok(tid),
        _ => Err(invalid()),
    }
}

pub(in crate::java) fn new_counter(e: &mut Engine, peer: u64) -> Result<u64, Error> {
    let tid = thread_id(e, peer)?;
    construct(e, &[COUNTER], |e, id, c| {
        assign(e, id, c, "tid", "J", Value::Long(tid))
    })
}

fn methods(owner: &str) -> &'static [(&'static str, &'static str, u32)] {
    match owner {
        INTERFACE => &[
            ("readLock", RETURN_LOCK, 1025),
            ("writeLock", RETURN_LOCK, 1025),
        ],
        OWNER => &[
            (
                "readLock",
                "()Ljava/util/concurrent/locks/ReentrantReadWriteLock$ReadLock;",
                1,
            ),
            (
                "writeLock",
                "()Ljava/util/concurrent/locks/ReentrantReadWriteLock$WriteLock;",
                1,
            ),
            ("readLock", RETURN_LOCK, 0x1041),
            ("writeLock", RETURN_LOCK, 0x1041),
        ],
        READ | WRITE => &[
            ("lock", "()V", 1),
            ("unlock", "()V", 1),
            ("tryLock", "()Z", 1),
        ],
        _ => &[],
    }
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    methods(owner).iter().map(|&(name, desc, flags)| Method {
        name: name.into(),
        descriptor: desc.into(),
        access_flags: flags,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    let Some(&(_, _, flags)) = methods(owner)
        .iter()
        .find(|&&(n, d, _)| n == name && d == desc)
    else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "invalid read/write lock method".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) fn interface(
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(
        target.owner.as_str(),
        "Ljava/util/concurrent/locks/Lock;" | "Ljava/util/concurrent/locks/ReadWriteLock;"
    ) {
        return Ok(None);
    }
    if target.owner == "Ljava/util/concurrent/locks/Lock;"
        && e.java_instances
            .values
            .get(&id)
            .is_some_and(|v| v.class == reentrant_lock::LOCK)
        && matches!(target.name.as_str(), "lock" | "unlock" | "tryLock")
        && reentrant_lock::declared(
            e,
            reentrant_lock::LOCK,
            &target.name,
            &target.descriptor,
            false,
        )?
    {
        return reentrant_lock::invoke(e, id, &target.name, args).map(Some);
    }
    invoke(e, target, id, args)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !target.owner.starts_with("Ljava/util/concurrent/locks/") {
        return Ok(None);
    }
    let owner = crate::java::classes::name(&target.owner)?;
    let Some(obj) = e.java_instances.values.get(&id) else {
        return Ok(None);
    };
    let class = match obj.class.as_str() {
        OWNER if matches!(owner.as_str(), OWNER | INTERFACE) => OWNER,
        READ if matches!(owner.as_str(), READ | LOCK) => READ,
        WRITE if matches!(owner.as_str(), WRITE | LOCK) => WRITE,
        _ => return Ok(None),
    };
    if owner == INTERFACE && !declared(e, INTERFACE, &target.name, &target.descriptor)? {
        return Ok(None);
    }
    if !declared(e, class, &target.name, &target.descriptor)? {
        return Ok(None);
    }
    if !args.is_empty() || obj.construction != Construction::Complete {
        return Err(invalid());
    }
    if class == OWNER {
        let (name, ty) = if target.name == "readLock" {
            ("readerLock", READ)
        } else {
            ("writerLock", WRITE)
        };
        return Ok(Some(Returned::Reference(reference(
            e, id, OWNER, name, ty,
        )?)));
    }
    let sync = reference(e, id, class, "sync", SYNC)?;
    state::operate(e, sync, class == READ, &target.name).map(Some)
}
