//! Android 16 libcore `ThreadGroup.java` lines 878–921. Guest dispatch does not
//! switch threads during these synchronous group updates.
mod inheritance;
#[cfg(test)]
mod lifecycle;
use super::{
    arrays,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(super) use inheritance::init2;

const OWNER: &str = "java/lang/ThreadGroup";
const GROUP: &str = "Ljava/lang/ThreadGroup;";
const THREADS: &str = "[Ljava/lang/Thread;";
const UNSTARTED: &str = "nUnstartedThreads";

fn field(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: GROUP.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

pub(super) fn main_group(e: &mut Engine) -> Result<u64, Error> {
    // Static field reads trigger initialization of the declaring class.
    match fields::read(e, OWNER, &field("mainThreadGroup", GROUP), 2)? {
        Operand::Reference(group) if group != 0 => Ok(group),
        _ => Err(Error::InvalidJavaField("missing mainThreadGroup".into())),
    }
}

fn destroyed(e: &mut Engine, group: u64) -> Result<bool, Error> {
    super::monitor::check_synchronized(e, group)?;
    match fields::read_instance(e, OWNER, &field("destroyed", "Z"), 3, group)? {
        Operand::Word(value) => Ok(value != 0),
        _ => Err(Error::InvalidJavaField(
            "invalid ThreadGroup.destroyed".into(),
        )),
    }
}

fn check_live(e: &mut Engine, group: u64) -> Result<(), Error> {
    if destroyed(e, group)? {
        return Err(Error::JavaLinkingUnavailable(
            "post-construction operation on destroyed ThreadGroup".into(),
        ));
    }
    Ok(())
}

fn count(e: &mut Engine, group: u64, name: &str) -> Result<i32, Error> {
    match fields::read_instance(e, OWNER, &field(name, "I"), 0, group)? {
        Operand::Word(value) => Ok(value as i32),
        _ => Err(Error::InvalidJavaField(format!(
            "invalid ThreadGroup.{name}"
        ))),
    }
}

fn set_count(
    e: &mut Engine,
    group: u64,
    method: &str,
    name: &str,
    value: i32,
) -> Result<(), Error> {
    fields::write_instance(
        e,
        OWNER,
        method,
        &field(name, "I"),
        0,
        group,
        Operand::Word(value as u32),
    )
}

// ThreadGroup.java:878–887. A DEX constructor unwinds with a Java
// exception, whereas native attachment also needs a pending JNI exception.
pub(super) fn reserve_child(e: &mut Engine, group: u64) -> Result<(), Error> {
    super::monitor::synchronized(e, group, |e| reserve(e, group))
}

pub(super) fn add_unstarted(e: &mut Engine, group: u64) -> Result<(), Error> {
    let result = reserve(e, group);
    if let Err(Error::UncaughtJavaException { object }) = &result {
        crate::jni::raise(e, *object)?;
    }
    result
}

fn ensure_accepting(e: &mut Engine, group: u64) -> Result<(), Error> {
    if destroyed(e, group)? {
        let object = super::constructors::throwable::from_reference(
            e,
            "java/lang/IllegalThreadStateException",
            0,
        )?;
        return Err(Error::UncaughtJavaException { object });
    }
    Ok(())
}

fn reserve(e: &mut Engine, group: u64) -> Result<(), Error> {
    ensure_accepting(e, group)?;
    let previous = count(e, group, UNSTARTED)?;
    set_count(
        e,
        group,
        "addUnstarted",
        UNSTARTED,
        previous.wrapping_add(1),
    )
}

// Undo only this constructor's reservation on a host-side failure.
// Other threads may have registered or departed since addUnstarted.
pub(super) fn cancel_reservation(e: &mut Engine, group: u64) -> Result<(), Error> {
    let previous = count(e, group, UNSTARTED)?;
    set_count(
        e,
        group,
        "addUnstarted",
        UNSTARTED,
        previous.wrapping_sub(1),
    )
}

// Thread.java:1068–1095 and ThreadGroup.java:900–941. The caller holds
// the peer monitor. Each group operation takes its own group monitor.
pub(super) fn add_child(e: &mut Engine, group: u64, peer: u64) -> Result<(), Error> {
    super::monitor::synchronized(e, group, |e| {
        if group != main_group(e)? || crate::jni::main_peer(e).is_none_or(|main| main == peer) {
            return Err(Error::JavaLinkingUnavailable(
                "thread start requires a secondary thread in the main group".into(),
            ));
        }
        add(e, group, peer)
    })
}

pub(super) fn thread_start_failed(e: &mut Engine, group: u64, peer: u64) -> Result<(), Error> {
    super::monitor::synchronized(e, group, |e| {
        let previous = count(e, group, UNSTARTED)?;
        prepare_removal(e, group, peer)?.apply(e)?;
        set_count(
            e,
            group,
            "threadStartFailed",
            UNSTARTED,
            previous.wrapping_add(1),
        )
    })
}

pub(super) fn add(e: &mut Engine, group: u64, thread: u64) -> Result<(), Error> {
    ensure_accepting(e, group)?;
    let used = count(e, group, "nthreads")?;
    let unstarted = count(e, group, UNSTARTED)?;
    let threads = field("threads", THREADS);
    let Operand::Reference(old) = fields::read_instance(e, OWNER, &threads, 2, group)? else {
        return Err(Error::InvalidJavaField(
            "invalid ThreadGroup.threads".into(),
        ));
    };
    let array = if old == 0 {
        arrays::allocate(e, OWNER, THREADS, 4)?
    } else if usize::try_from(used).ok() == Some(arrays::length(e, old)?) {
        // Arrays.copyOf preserves the runtime component type.
        let ty = arrays::descriptor(e, old)
            .ok_or_else(|| Error::InvalidJavaField("missing thread array descriptor".into()))?
            .to_owned();
        let new = arrays::allocate(e, OWNER, &ty, used.wrapping_mul(2))?;
        for i in 0..used {
            let item = arrays::get_reference(e, old, i)?;
            arrays::put_reference(e, new, i, item)?;
        }
        new
    } else {
        old
    };
    if array != old {
        fields::write_instance(
            e,
            OWNER,
            "add",
            &threads,
            2,
            group,
            Operand::Reference(array),
        )?;
    }
    arrays::put_reference(e, array, used, thread)?;
    set_count(e, group, "add", "nthreads", used.wrapping_add(1))?;
    // Java int arithmetic permits a negative count when add has no matching reservation.
    set_count(e, group, "add", UNSTARTED, unstarted.wrapping_sub(1))
}

pub(super) struct Removal {
    group: u64,
    array: u64,
    index: i32,
    last: i32,
}

#[cfg(test)]
pub(super) fn remove_attached(e: &mut Engine, group: u64, thread: u64) -> Result<(), Error> {
    prepare_removal(e, group, thread)?.apply(e)
}

/// Android 16 `ThreadGroup.threadTerminated` and `remove` (lines 954–990).
/// Retaining the main peer keeps both the notification and daemon destruction
/// branches unreachable for this supported detach path.
pub(super) fn prepare_removal(e: &mut Engine, group: u64, thread: u64) -> Result<Removal, Error> {
    let main = crate::jni::main_peer(e)
        .ok_or_else(|| Error::JavaLinkingUnavailable("missing main thread peer".into()))?;
    if thread == main || group != main_group(e)? {
        return Err(Error::JavaLinkingUnavailable(
            "detach requires a secondary thread in the main group".into(),
        ));
    }
    check_live(e, group)?;
    let used = count(e, group, "nthreads")?;
    if used <= 1 {
        return Err(Error::JavaLinkingUnavailable(
            "last thread removal requires group notification and possible daemon destruction"
                .into(),
        ));
    }
    let Operand::Reference(array) =
        fields::read_instance(e, OWNER, &field("threads", THREADS), 2, group)?
    else {
        return Err(Error::InvalidJavaField(
            "invalid ThreadGroup.threads".into(),
        ));
    };
    if arrays::descriptor(e, array) != Some(THREADS) || used as usize > arrays::length(e, array)? {
        return Err(Error::InvalidJavaField(
            "invalid main thread group array or count".into(),
        ));
    }

    // Validate the entire live prefix before shifting any references.
    let mut found = None;
    let mut has_main = false;
    for i in 0..used {
        let member = arrays::get_reference(e, array, i)?;
        if !e
            .java_instances
            .values
            .get(&member)
            .is_some_and(|instance| {
                instance.construction == super::instances::Construction::Complete
            })
            || !super::assignability::reference(e, member, "Ljava/lang/Thread;")?
        {
            return Err(Error::InvalidJavaObject("invalid main group member".into()));
        }
        has_main |= member == main;
        if member == thread && found.replace(i).is_some() {
            return Err(Error::InvalidJavaObject("duplicate attached thread".into()));
        }
    }
    if !has_main {
        return Err(Error::JavaLinkingUnavailable(
            "main group lacks its leader".into(),
        ));
    }
    let index = found
        .ok_or_else(|| Error::InvalidJavaObject("attached thread absent from main group".into()))?;
    Ok(Removal {
        group,
        array,
        index,
        last: used - 1,
    })
}

impl Removal {
    pub(super) fn apply(self, e: &mut Engine) -> Result<(), Error> {
        let Self {
            group,
            array,
            index,
            last,
        } = self;
        for i in index..last {
            let next = arrays::get_reference(e, array, i + 1)?;
            arrays::put_reference(e, array, i, next)?;
        }
        arrays::put_reference(e, array, last, 0)?;
        set_count(e, group, "remove", "nthreads", last)
    }
}

// ThreadGroup.uncaughtException delegates to its parent until the root.
pub(super) fn check_uncaught_chain(e: &mut Engine, main: u64) -> Result<(), Error> {
    let Operand::Reference(system) = fields::read(e, OWNER, &field("systemThreadGroup", GROUP), 2)?
    else {
        return Err(Error::InvalidJavaObject("missing system group".into()));
    };
    for (group, parent) in [(main, system), (system, 0)] {
        if !e.java_instances.values.get(&group).is_some_and(|v| {
            v.class == OWNER && v.construction == super::instances::Construction::Complete
        }) || !matches!(fields::read_instance(e, OWNER, &field("parent", GROUP), 2, group)?, Operand::Reference(p) if p == parent)
        {
            return Err(Error::JavaLinkingUnavailable(
                "custom uncaught exception group chain".into(),
            ));
        }
    }
    Ok(())
}
