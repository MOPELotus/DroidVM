//! Android 16 Thread.java:1117–1121. Calling run directly never starts a
//! thread. The resolved framework body invokes the target on the caller's tid.
use super::{native_virtual, Frame, Register};
use crate::java::{
    constructors::throwable,
    linking::{virtual_method, Dispatch},
    thread_current,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const THREAD: &str = "java/lang/Thread";
const RUNNABLE: &str = "Ljava/lang/Runnable;";

fn run(owner: &str) -> MemberReference {
    MemberReference {
        owner: owner.into(),
        name: "run".into(),
        descriptor: "()V".into(),
    }
}

pub(super) fn frame(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    mut receiver: u64,
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if receiver == 0 {
        match dispatch {
            Dispatch::Interface if target.owner == RUNNABLE => {
                let msg = "Attempt to invoke interface method 'void java.lang.Runnable.run()' on a null object reference";
                return Err(Error::UncaughtJavaException {
                    object: throwable::null_with_message(e, msg)?,
                });
            }
            Dispatch::Virtual => native_virtual::check_null_virtual(e, target)?,
            _ => {}
        }
    }
    let mut resolved = virtual_method(e, caller, target, receiver, dispatch)?;
    // A Thread is itself a Runnable. Follow chained targets iteratively
    // within the DEX call depth limit, including malformed cyclic graphs.
    for _ in e.java_methods.execution_depth..128 {
        let (owner, index) = resolved;
        if owner != THREAD {
            return native_virtual::resolved_frame(
                e,
                owner,
                index,
                &[Register::Reference(receiver)],
            )
            .map(Some);
        }
        if !thread_current::declared(e, THREAD, "run", "()V", false)? {
            return Err(Error::InvalidJavaMethod("missing Thread.run".into()));
        }
        let key = (THREAD.into(), "target".into(), RUNNABLE.into());
        let Some(&Value::Reference(next)) = e.java_instances.values[&receiver].fields.get(&key)
        else {
            return Err(Error::InvalidJavaObject("missing Thread.target".into()));
        };
        if next == 0 {
            return Ok(None);
        }
        receiver = next;
        resolved = virtual_method(e, THREAD, &run(RUNNABLE), receiver, Dispatch::Interface)?;
    }
    Err(Error::InvalidJavaMethod("DEX call depth exceeded".into()))
}

/// Called after attaching the new guest thread and selecting its tid.
pub(crate) fn run_thread(e: &mut Engine, peer: u64) -> Result<(), Error> {
    invoke(e, peer, Dispatch::Virtual)
}

pub(super) fn jni_invoke(
    e: &mut Engine,
    peer: u64,
    mirror: Option<u64>,
) -> Result<super::Returned, Error> {
    match mirror {
        Some(class) => invoke(e, peer, Dispatch::Nonvirtual(class))?,
        None => crate::java::run_thread(e, peer)?,
    }
    Ok(super::Returned::Void)
}

fn invoke(e: &mut Engine, peer: u64, dispatch: Dispatch) -> Result<(), Error> {
    let target = run("Ljava/lang/Thread;");
    let Some(entry) = frame(e, THREAD, &target, peer, dispatch)? else {
        return Ok(());
    };
    match super::execute_entry(entry, Some(e))? {
        super::Returned::Void => Ok(()),
        _ => Err(Error::InvalidJavaMethod(
            "Thread.run returned a value".into(),
        )),
    }
}

#[cfg(test)]
mod tests;
