//! Android 16 Looper.java:118–145,442–445. These entry points expose
//! preparation failures to the host and do not run a dispatch loop.
use super::{read, KEY, OWNER, TY};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    monitor, thread_current,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

fn prepare(e: &mut Engine, quit_allowed: bool) -> Result<u64, Error> {
    if e.my_looper()? != 0 {
        return Err(Error::InvalidJavaObject(
            "Only one Looper may be created per thread".into(),
        ));
    }
    let key = read(e, "sThreadLocal", KEY)?;
    let looper = construct(e, &[OWNER], |e, id, _| {
        let queue = e.new_combined_message_queue(quit_allowed)?;
        assign(
            e,
            id,
            OWNER,
            "mQueue",
            "Landroid/os/MessageQueue;",
            Value::Reference(queue),
        )?;
        let thread = thread_current::current(e)?;
        assign(
            e,
            id,
            OWNER,
            "mThread",
            "Ljava/lang/Thread;",
            Value::Reference(thread),
        )
    })?;
    e.thread_local_set(key, looper)?;
    Ok(looper)
}
impl Engine {
    /// Prepare a quit-capable loop for the current attached thread.
    pub fn prepare_looper(&mut self) -> Result<u64, Error> {
        prepare(self, true)
    }
    /// Prepare the thread-local loop before attempting process-wide publication.
    /// A second thread retains its binding if the main slot was already taken.
    pub fn prepare_main_looper(&mut self) -> Result<u64, Error> {
        prepare(self, false)?;
        let mirror = self.intern_class(OWNER)?;
        monitor::synchronized(self, mirror, |e| {
            if read(e, "sMainLooper", TY)? != 0 {
                return Err(Error::InvalidJavaObject(
                    "The main Looper has already been prepared.".into(),
                ));
            }
            let looper = e.my_looper()?;
            let target = MemberReference {
                owner: TY.into(),
                name: "sMainLooper".into(),
                descriptor: TY.into(),
            };
            fields::write(
                e,
                OWNER,
                "prepareMainLooper",
                &target,
                2,
                Operand::Reference(looper),
            )?;
            Ok(looper)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{java::thread_peer_tests::child, jni, QueueBuild, RegisterARM64};
    fn configure(e: &mut Engine) {
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
    }
    fn check(e: &Engine, id: u64, peer: u64, quit: bool) {
        let obj = &e.java_instances.values[&id];
        assert_eq!(
            obj.fields[&(OWNER.into(), "mThread".into(), "Ljava/lang/Thread;".into())],
            Value::Reference(peer)
        );
        let Value::Reference(queue) = obj.fields[&(
            OWNER.into(),
            "mQueue".into(),
            "Landroid/os/MessageQueue;".into(),
        )] else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&queue].fields[&(
                "android/os/MessageQueue".into(),
                "mQuitAllowed".into(),
                "Z".into()
            )],
            Value::Boolean(quit)
        );
    }
    #[test]
    fn missing_queue_configuration_does_not_publish_or_block_retry() {
        let mut e = Engine::new().unwrap();
        let main = jni::start_main(&mut e).unwrap();
        assert!(e.prepare_main_looper().is_err());
        assert_eq!(e.my_looper().unwrap(), 0);
        assert_eq!(e.main_looper().unwrap(), 0);
        configure(&mut e);
        let local = e.prepare_looper().unwrap();
        check(&e, local, main, true);
        assert!(e.prepare_main_looper().is_err());
        assert_eq!(e.main_looper().unwrap(), 0);
        assert_eq!(e.my_looper().unwrap(), local);
    }
    #[test]
    fn main_publication_preserves_other_threads_prepared_binding() {
        let mut e = Engine::new().unwrap();
        let main = jni::start_main(&mut e).unwrap();
        configure(&mut e);
        let first = e.prepare_main_looper().unwrap();
        check(&e, first, main, false);
        assert!(e.prepare_looper().is_err());
        assert_eq!(e.my_looper().unwrap(), first);
        let out = e.alloc_data(8, 8).unwrap();
        child(&mut e);
        e.set_ret(e.jvm).unwrap();
        e.uc.reg_write(RegisterARM64::X1, out).unwrap();
        e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        jni::jvm_call(&mut e, 4).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        let worker = thread_current::current(&e).unwrap();
        assert_ne!(worker, main);
        assert_eq!(e.my_looper().unwrap(), 0);
        assert_eq!(e.main_looper().unwrap(), first);
        assert!(e.prepare_main_looper().is_err());
        let second = e.my_looper().unwrap();
        assert_ne!(first, second);
        check(&e, second, worker, false);
        let mirror = e.intern_class(OWNER).unwrap();
        assert!(monitor::unlocked(&e, mirror).unwrap());
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(e.my_looper().unwrap(), first);
        assert_eq!(e.main_looper().unwrap(), first);
    }
}
