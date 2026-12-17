//! Android 16 Thread.java:509–586,712–714,811–818.
//! Java construction reserves a place in the group. The VM attaches
//! a native peer only when the application starts this thread.
use super::{
    anonymous_name, assign, initialize_locks, invalid, next_id, thread_group, Construction, Engine,
    Error, Value, OWNER,
};
use crate::java::{assignability, monitor, thread_current};

const RUNNABLE: &str = "Ljava/lang/Runnable;";
const GROUP: &str = "Ljava/lang/ThreadGroup;";

fn synchronized_counter<T>(
    e: &mut Engine,
    call: fn(&mut Engine) -> Result<T, Error>,
) -> Result<T, Error> {
    // If no Thread.class mirror exists there is no observable competing lock.
    match e.classes.get(OWNER).copied() {
        Some(class) => monitor::synchronized(e, class, call),
        None => call(e),
    }
}

pub(in crate::java::constructors) fn runnable(
    e: &mut Engine,
    id: u64,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Reference(target)) = argument else {
        return Err(invalid("missing Runnable argument"));
    };
    if !assignability::reference(e, target, RUNNABLE)?
        || (target != 0
            && !e.java_instances.values.get(&target).is_some_and(|v| {
                v.construction == Construction::Complete
                    || (v.construction == Construction::Running(e.current_tid)
                        && v.constructed_owners.contains("java/lang/Object"))
            }))
    {
        return Err(invalid("expected constructed Runnable target"));
    }
    let name = synchronized_counter(e, anonymous_name)?;
    initialize_locks(e, id)?;
    assign(
        e,
        id,
        OWNER,
        "name",
        "Ljava/lang/String;",
        Value::Reference(name),
    )?;
    let parent = thread_current::current(e)?;
    let fields = &e.java_instances.values[&parent].fields;
    let field = |name: &str, ty: &str| fields.get(&(OWNER.into(), name.into(), ty.into()));
    let (
        Some(&Value::Reference(group)),
        Some(&Value::Boolean(daemon)),
        Some(&Value::Int(priority)),
    ) = (
        field("group", GROUP),
        field("daemon", "Z"),
        field("priority", "I"),
    )
    else {
        return Err(invalid("invalid parent Thread fields"));
    };
    thread_group::reserve_child(e, group)?;
    let result = (|| {
        assign(e, id, OWNER, "group", GROUP, Value::Reference(group))?;
        assign(e, id, OWNER, "daemon", "Z", Value::Boolean(daemon))?;
        assign(e, id, OWNER, "priority", "I", Value::Int(priority))?;
        assign(e, id, OWNER, "target", RUNNABLE, Value::Reference(target))?;
        thread_group::init2(e, id, parent)?;
        assign(e, id, OWNER, "stackSize", "J", Value::Long(0))?;
        let tid = synchronized_counter(e, next_id)?;
        assign(e, id, OWNER, "tid", "J", Value::Long(tid))?;
        e.java_instances
            .values
            .get_mut(&id)
            .unwrap()
            .constructed_owners
            .insert(OWNER.into());
        Ok(())
    })();
    // A guest exception after addUnstarted does not undo the reservation.
    // Roll back only when the VM could not execute the constructor.
    if matches!(result,Err(ref err) if !matches!(err,Error::UncaughtJavaException{..})) {
        thread_group::cancel_reservation(e, group)?;
    }
    result
}
