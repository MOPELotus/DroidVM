//! Android 16 Java and runtime thread construction.
mod runnable;
use super::{assign, declarations, invalid, run_owner, Construction, Value};
use crate::java::{
    access_controller, classes,
    fields::{self, Operand},
    instances, thread_group,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(super) use runnable::runnable;
use std::sync::Arc;

const OWNER: &str = "java/lang/Thread";
const TYPE: &str = "Ljava/lang/Thread;";
const OBJECT: &str = "Ljava/lang/Object;";

fn lock(e: &mut Engine) -> Result<u64, Error> {
    let object = instances::allocate(e, OWNER, OBJECT)?;
    let target = MemberReference {
        owner: OBJECT.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    if !super::invoke(e, &target, object)? {
        return Err(invalid("Thread lock constructor unavailable"));
    }
    Ok(object)
}

fn counter(name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: TYPE.into(),
        name: name.into(),
        descriptor: ty.into(),
    }
}

// Each counter update executes without yielding to another guest thread.
fn anonymous_name(e: &mut Engine) -> Result<u64, Error> {
    let field = counter("threadInitNumber", "I");
    let Operand::Word(old) = fields::read(e, OWNER, &field, 0)? else {
        return Err(invalid("invalid thread name counter"));
    };
    fields::write(
        e,
        OWNER,
        "nextThreadNum",
        &field,
        0,
        Operand::Word(old.wrapping_add(1)),
    )?;
    strings::create(
        e,
        &format!("Thread-{}", old as i32)
            .encode_utf16()
            .collect::<Vec<_>>(),
    )
}

fn next_id(e: &mut Engine) -> Result<i64, Error> {
    let field = counter("threadSeqNumber", "J");
    let Operand::Wide(old) = fields::read(e, OWNER, &field, 1)? else {
        return Err(invalid("invalid thread sequence counter"));
    };
    let next = old.wrapping_add(1);
    fields::write(e, OWNER, "nextThreadID", &field, 1, Operand::Wide(next))?;
    Ok(next as i64)
}

fn initialize_locks(e: &mut Engine, object: u64) -> Result<[u64; 2], Error> {
    let parent = declarations()
        .iter()
        .find(|d| d.class == "java/lang/Object" && d.descriptor == "()V")
        .ok_or_else(|| invalid("missing Thread superclass constructor"))?;
    run_owner(e, object, parent, None)?;
    let locks = [lock(e)?, lock(e)?];
    for (field, value) in ["lock", "blockerLock"].into_iter().zip(locks) {
        assign(e, object, OWNER, field, OBJECT, Value::Reference(value))?;
    }
    Ok(locks)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Reserve,
    Name,
    Id,
    Add,
}

#[derive(Clone, Copy)]
pub(crate) struct PendingPeer {
    native: u64,
    object: u64,
    locks: [u64; 2],
    pub(crate) group: u64,
    name: Option<u64>,
    priority: i32,
    pub(crate) daemon: bool,
    step: Step,
    context: Option<u64>,
    pub(crate) waiting_on: u64,
}

impl PendingPeer {
    // The partially constructed receiver and both private monitors have
    // no published references. Interleaved guest allocations preclude
    // rewinding the arena across a scheduler switch.
    pub(crate) fn discard(self, e: &mut Engine) -> Result<(), Error> {
        if self.step != Step::Reserve {
            thread_group::cancel_reservation(e, self.group)?;
        }
        if let Some(context) = self.context {
            e.java_instances.discard_unpublished(context);
        }
        for id in [self.object, self.locks[0], self.locks[1]] {
            e.java_instances.discard_unpublished(id);
        }
        if let Some(name) = self.name {
            e.strings.discard_unpublished_name(name);
        }
        Ok(())
    }
}

fn initialize_fields(e: &mut Engine, pending: &mut PendingPeer, name: u64) -> Result<(), Error> {
    let PendingPeer {
        object,
        priority,
        daemon,
        ..
    } = *pending;
    assign(
        e,
        object,
        OWNER,
        "name",
        "Ljava/lang/String;",
        Value::Reference(name),
    )?;
    assign(e, object, OWNER, "priority", "I", Value::Int(priority))?;
    assign(e, object, OWNER, "daemon", "Z", Value::Boolean(daemon))?;
    // ART makes this freshly allocated receiver current before invoking the
    // constructor. Its context loader and inheritable thread locals are null.
    let context = access_controller::get_context(e)?;
    pending.context = Some(context);
    assign(
        e,
        object,
        OWNER,
        "inheritedAccessControlContext",
        "Ljava/security/AccessControlContext;",
        Value::Reference(context),
    )?;
    assign(e, object, OWNER, "stackSize", "J", Value::Long(0))?;
    Ok(())
}

pub(in crate::java) struct NamedPeer {
    pub object: u64,
    pub name: u64,
    pub units: Arc<[u16]>,
}

#[cfg(test)]
pub(in crate::java) fn create(
    e: &mut Engine,
    native: u64,
    group: u64,
    name: Option<&[u16]>,
    priority: i32,
    daemon: bool,
) -> Result<u64, Error> {
    Ok(create_named(e, native, group, name, priority, daemon)?.object)
}

pub(in crate::java) fn create_named(
    e: &mut Engine,
    native: u64,
    group: u64,
    name: Option<&[u16]>,
    priority: i32,
    daemon: bool,
) -> Result<NamedPeer, Error> {
    let mut pending = begin(e, native, group, name, priority, daemon)?;
    finish(e, &mut pending)
}

pub(in crate::java) fn begin(
    e: &mut Engine,
    native: u64,
    group: u64,
    name: Option<&[u16]>,
    priority: i32,
    daemon: bool,
) -> Result<PendingPeer, Error> {
    if native == 0 || !crate::java::is_thread_group(e, group)? || !(1..=10).contains(&priority) {
        return Err(invalid("invalid runtime Thread arguments"));
    }
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    let class = &e.java_methods.classes[OWNER];
    if class.source.is_some()
        || class.definition.parent.as_deref() != Some(OBJECT)
        || class.state != classes::State::Initialized
    {
        return Err(invalid("untrusted runtime Thread declaration"));
    }
    let name = name.map(|units| strings::create(e, units)).transpose()?;
    let object = instances::allocate(e, OWNER, TYPE)?;
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Running(e.current_tid);
    let locks = initialize_locks(e, object)?;
    assign(
        e,
        object,
        OWNER,
        "group",
        "Ljava/lang/ThreadGroup;",
        Value::Reference(group),
    )?;
    Ok(PendingPeer {
        native,
        object,
        locks,
        group,
        name,
        priority,
        daemon,
        step: Step::Reserve,
        context: None,
        waiting_on: group,
    })
}

// Cooperative scheduling only switches on contention. If Thread.class
// has never been materialized no guest can own its monitor.
fn synchronized<T>(
    e: &mut Engine,
    lock: Option<u64>,
    run: impl FnOnce(&mut Engine) -> Result<T, Error>,
) -> Result<T, Error> {
    let Some(lock) = lock else { return run(e) };
    if crate::java::monitor::contended(e, lock)? {
        return Err(Error::MonitorBlocked(lock));
    }
    e.scheduler.poll_timers()?;
    e.scheduler.reserve_wakes(2)?;
    let result = run(e);
    e.scheduler.release_monitor(lock)?;
    result
}

pub(in crate::java) fn finish(
    e: &mut Engine,
    pending: &mut PendingPeer,
) -> Result<NamedPeer, Error> {
    let PendingPeer {
        native,
        object,
        group,
        ..
    } = *pending;
    let expected = if pending.step == Step::Add {
        Construction::Complete
    } else {
        Construction::Running(e.current_tid)
    };
    if e.java_instances.values[&object].construction != expected {
        return Err(invalid("Thread constructor resumed by wrong thread"));
    }
    let class = e.classes.get(OWNER).copied();
    if pending.step == Step::Reserve {
        synchronized(e, Some(group), |e| thread_group::add_unstarted(e, group))?;
        pending.step = Step::Name;
    }
    if pending.step == Step::Name {
        let name = match pending.name {
            Some(name) => name,
            None => synchronized(e, class, anonymous_name)?,
        };
        pending.name = Some(name);
        initialize_fields(e, pending, name)?;
        pending.step = Step::Id;
    }
    if pending.step == Step::Id {
        let tid = synchronized(e, class, next_id)?;
        assign(e, object, OWNER, "tid", "J", Value::Long(tid))?;
        let instance = e.java_instances.values.get_mut(&object).unwrap();
        instance.constructed_owners.insert(OWNER.into());
        instance.construction = Construction::Complete;
        assign(
            e,
            object,
            OWNER,
            "nativePeer",
            "J",
            Value::Long(native as i64),
        )?;
        pending.step = Step::Add;
    }
    let name = pending
        .name
        .ok_or_else(|| invalid("missing constructed thread name"))?;
    let units = strings::contents(e, name)?;
    synchronized(e, Some(group), |e| thread_group::add(e, group, object))?;
    Ok(NamedPeer {
        object,
        name,
        units,
    })
}
