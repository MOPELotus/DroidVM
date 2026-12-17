//! Link an already constructed and grouped Java Thread to its ART peer.
use super::{reference, thread_current, Engine, Error, Value};
use crate::java::arrays;

const THREAD: &str = "java/lang/Thread";
const GROUP: &str = "java/lang/ThreadGroup";
const GROUP_T: &str = "Ljava/lang/ThreadGroup;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Java thread start state".into())
}

// Thread.start already published the object. Validate membership directly
// without allocating a second Java tid, acquiring a monitor or re-running add.
fn check_group(e: &Engine, peer: u64) -> Result<(), Error> {
    let group = reference(e, peer, "group", GROUP_T)?;
    if e.java_methods.classes[GROUP]
        .fields
        .get(&("mainThreadGroup".into(), GROUP_T.into()))
        != Some(&Value::Reference(group))
    {
        return Err(Error::JavaLinkingUnavailable(
            "custom Java thread group lifecycle".into(),
        ));
    }
    let fields = &e
        .java_instances
        .values
        .get(&group)
        .filter(|i| i.class == GROUP)
        .ok_or_else(invalid)?
        .fields;
    let field = |name: &str, ty: &str| fields.get(&(GROUP.into(), name.into(), ty.into()));
    let (Some(&Value::Int(count)), Some(&Value::Reference(members)), Some(Value::Boolean(false))) = (
        field("nthreads", "I"),
        field("threads", "[Ljava/lang/Thread;"),
        field("destroyed", "Z"),
    ) else {
        return Err(invalid());
    };
    if count < 2 || count as usize > arrays::length(e, members)? {
        return Err(invalid());
    }
    let main = crate::jni::main_peer(e).ok_or_else(invalid)?;
    let mut has_main = false;
    let mut found = false;
    for i in 0..count {
        let id = arrays::get_reference(e, members, i)?;
        has_main |= id == main;
        if id == peer && std::mem::replace(&mut found, true) {
            return Err(invalid());
        }
    }
    if !has_main || !found {
        return Err(invalid());
    }
    Ok(())
}

impl Engine {
    pub(crate) fn link_java_child(
        &mut self,
        peer: u64,
        daemon: bool,
        native: u64,
    ) -> Result<u64, Error> {
        if thread_current::native_peer(self, peer)? != 0 {
            return Err(invalid());
        }
        check_group(self, peer)?;
        reference(self, peer, "lock", "Ljava/lang/Object;")?;
        let name = reference(self, peer, "name", "Ljava/lang/String;")?;
        let units = crate::strings::contents(self, name)?;
        let fields = &self.java_instances.values[&peer].fields;
        if fields.get(&(THREAD.into(), "daemon".into(), "Z".into()))
            != Some(&Value::Boolean(daemon))
        {
            return Err(invalid());
        }
        let Some(&Value::Int(priority)) =
            fields.get(&(THREAD.into(), "priority".into(), "I".into()))
        else {
            return Err(invalid());
        };
        crate::pthread::set_java_child_priority(self, priority)?;
        self.thread_names.set_art_name(self.current_tid, &units);
        let key = (THREAD.into(), "nativePeer".into(), "J".into());
        *self
            .java_instances
            .values
            .get_mut(&peer)
            .unwrap()
            .fields
            .get_mut(&key)
            .unwrap() = Value::Long(native as i64);
        Ok(name)
    }
}
