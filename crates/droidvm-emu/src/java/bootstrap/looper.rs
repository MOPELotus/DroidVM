//! Android 16 Looper.java:71–110,150–154,429–430,523–525.
mod dispatch;
mod prepare;
use super::class_value::store;
use crate::java::{
    classes,
    fields::{self, Operand},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const OWNER: &str = "android/os/Looper";
const TY: &str = "Landroid/os/Looper;";
const KEY: &str = "Ljava/lang/ThreadLocal;";
const LOOKUP: &str = "()Landroid/os/Looper;";
const THREAD: &str = "()Ljava/lang/Thread;";
const NAMES: [&str; 2] = ["getMainLooper", "myLooper"];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = droidvm_apk::dex::Method> {
    let matches = owner == OWNER;
    NAMES
        .into_iter()
        .filter(move |_| matches)
        .map(|name| droidvm_apk::dex::Method {
            name: name.into(),
            descriptor: LOOKUP.into(),
            access_flags: 9,
            code: None,
        })
        .chain(matches.then(|| droidvm_apk::dex::Method {
            name: "getThread".into(),
            descriptor: THREAD.into(),
            access_flags: 1,
            code: None,
        }))
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !NAMES.contains(&name) || desc != LOOKUP {
        return Ok(false);
    }
    verify(e, name, desc, 9)
}

pub(in crate::java) fn thread_declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || name != "getThread" || desc != THREAD {
        return Ok(false);
    }
    verify(e, name, desc, 1)
}

fn verify(e: &Engine, name: &str, desc: &str, flags: u32) -> Result<bool, Error> {
    let valid = e.java_methods.classes.get(OWNER).is_some_and(|class| {
        class.source.is_none()
            && matches!(
                class.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::Looper)
            )
            && class.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == flags
                    && m.code.is_none()
            })
    });
    if !valid {
        return Err(Error::InvalidJavaMethod(
            "unexpected Looper declaration".into(),
        ));
    }
    Ok(true)
}

// The final field is the peer captured when the receiver was prepared.
// Its identity does not depend on which attached thread calls getThread.
pub(in crate::java) fn thread(e: &mut Engine, receiver: u64) -> Result<u64, Error> {
    use crate::java::instances::Construction;
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|v| v.class == OWNER && v.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject(
            "unconstructed Looper receiver".into(),
        ));
    }
    let field = MemberReference {
        owner: TY.into(),
        name: "mThread".into(),
        descriptor: "Ljava/lang/Thread;".into(),
    };
    let Operand::Reference(id) = fields::read_instance(e, OWNER, &field, 2, receiver)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == "java/lang/Thread" && v.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject("invalid Looper thread".into()));
    }
    Ok(id)
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let id = e.new_thread_local()?;
    store(e, OWNER, "sThreadLocal", KEY, Operand::Reference(id))
}
fn read(e: &mut Engine, name: &str, descriptor: &str) -> Result<u64, Error> {
    let target = MemberReference {
        owner: TY.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    match fields::read(e, OWNER, &target, 2)? {
        Operand::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
impl Engine {
    /// Read the calling Java thread's binding, installing null on first access.
    pub fn my_looper(&mut self) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let key = read(self, "sThreadLocal", KEY)?;
        let id = self.thread_local_get(key)?;
        if !crate::java::assignability::reference(self, id, TY)? {
            return Err(Error::InvalidJavaObject("Looper binding".into()));
        }
        Ok(id)
    }
    /// Read the synchronized process-wide slot, independent of `myLooper()`.
    pub fn main_looper(&mut self) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let mirror = self.intern_class(OWNER)?;
        monitor::synchronized(self, mirror, |e| read(e, "sMainLooper", TY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{java::values::Value, jni};
    #[test]
    fn global_lookup_does_not_install_a_thread_binding() {
        let mut e = Engine::new().unwrap();
        let peer = jni::start_main(&mut e).unwrap();
        let map = |vm: &Engine| {
            vm.java_instances.values[&peer].fields[&(
                "java/lang/Thread".into(),
                "threadLocals".into(),
                "Ljava/lang/ThreadLocal$ThreadLocalMap;".into(),
            )]
                .clone()
        };
        assert_eq!(e.main_looper().unwrap(), 0);
        let mirror = e.intern_class(OWNER).unwrap();
        assert!(monitor::unlocked(&e, mirror).unwrap());
        assert_eq!(map(&e), Value::Reference(0));
        let key = read(&mut e, "sThreadLocal", KEY).unwrap();
        assert_ne!(key, 0);
        assert_eq!(e.my_looper().unwrap(), 0);
        let first = map(&e);
        assert_ne!(first, Value::Reference(0));
        assert_eq!(e.my_looper().unwrap(), 0);
        assert_eq!(map(&e), first);
        assert_eq!(read(&mut e, "sThreadLocal", KEY).unwrap(), key);
        e.thread_local_set(key, peer).unwrap();
        assert!(e.my_looper().is_err());
        assert_eq!(e.main_looper().unwrap(), 0);
    }
}
