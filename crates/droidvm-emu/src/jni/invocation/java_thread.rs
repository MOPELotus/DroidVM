//! Android 16 ART thread.cc:621–655,845–906,2654–2702.
use super::{detach_current, install_env_with_mode, is_attached, main_peer, Engine, Error};

// The caller temporarily selects the newly started pthread. The parent's
// managed frames may still be live. Do not enter Java or resolve classes.
pub(crate) fn bind_java_thread(e: &mut Engine, peer: u64, daemon: bool) -> Result<(), Error> {
    if main_peer(e).is_none()
        || !crate::pthread::running_child(e)?
        || is_attached(e)
        || super::super::pending(e).is_some()
        || e.jni_state
            .environments
            .values()
            .any(|r| r.java_peer == Some(peer))
    {
        return Err(Error::JniContext(
            "Java thread requires a fresh child and peer".into(),
        ));
    }
    install_env_with_mode(e, daemon)?;
    let record = e.jni_state.environments[&e.current_tid];
    let name = match e.link_java_child(peer, daemon, record.thread()) {
        Ok(name) => name,
        Err(error) => {
            record.release(e)?;
            e.jni_state.environments.remove(&e.current_tid);
            // No code could observe this unpublished environment.
            e.jni_state.next_peer -= 1;
            return Err(error);
        }
    };
    let child = e.jni_state.environments.get_mut(&e.current_tid).unwrap();
    child.java_peer = Some(peer);
    child.cached_name = Some(name);
    child.java_started = true;
    Ok(())
}

pub(crate) fn unbind_java_thread(e: &mut Engine) -> Result<(), Error> {
    e.java_methods.check_thread_switch()?;
    if !crate::pthread::running_child(e)?
        || !e
            .jni_state
            .environments
            .get(&e.current_tid)
            .is_some_and(|r| r.java_started)
    {
        return Err(Error::JniContext("expected a Java-started child".into()));
    }
    // Propagate MonitorBlocked with the saved detach phase intact. A caller
    // without a cooperative continuation must stop before exiting the pthread.
    detach_current(e)
}
