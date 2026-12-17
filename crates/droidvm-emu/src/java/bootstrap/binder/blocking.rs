//! Android 16 Binder.java:95,238–250,761–763,788–793. Direct calls
//! apply only to guest-local Binder instances, never `BinderProxy`.
use super::{invoke, OWNER};
use crate::java::{
    bootstrap::log,
    bytecode::{Register, Returned},
    classes,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

fn call(e: &mut Engine, id: u64, name: &str, ty: &str, args: &[Register]) -> Result<u64, Error> {
    let target = MemberReference {
        owner: "Landroid/os/IBinder;".into(),
        name: name.into(),
        descriptor: ty.into(),
    };
    match invoke(e, OWNER, &target, id, args, 0x72)? {
        Some(Returned::Reference(object)) => Ok(object),
        _ => Err(Error::JavaLinkingUnavailable(format!(
            "Binder.allowBlocking requires guest IBinder.{name}"
        ))),
    }
}

fn descriptor(e: &mut Engine, id: u64) -> Result<u64, Error> {
    call(e, id, "getInterfaceDescriptor", "()Ljava/lang/String;", &[])
}

fn warn(e: &mut Engine, id: u64) -> Result<(), Error> {
    // Binder itself inherits Object.java:121–136,315–317. Subclasses
    // may override either method, so use the guest dispatch for those.
    let mut text = "Unable to allow blocking on interface "
        .encode_utf16()
        .collect::<Vec<_>>();
    if e.java_instances.values[&id].class == OWNER {
        let hash = e.managed_identity_hash(id)?;
        text.extend(format!("android.os.Binder@{hash:x}").encode_utf16());
    } else {
        let object = crate::java::builder::object_string(e, id)?;
        if object == 0 {
            text.extend("null".encode_utf16());
        } else {
            text.extend_from_slice(&strings::contents(e, object)?);
        }
    }
    let tag = e.intern_utf16_string(&"Binder".encode_utf16().collect::<Vec<_>>())?;
    let message = e.new_utf16_string(&text)?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::invoke(e, "w", tag, message, None)?;
    Ok(())
}

impl Engine {
    /// Evaluate the local or null branch of `Binder.allowBlocking`. A local
    /// descriptor with no attached interface writes a guest warning.
    pub fn allow_blocking_local_binder(&mut self, id: u64) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if id != 0 && descriptor(self, id)? != 0 {
            let name = descriptor(self, id)?;
            let owner = call(
                self,
                id,
                "queryLocalInterface",
                "(Ljava/lang/String;)Landroid/os/IInterface;",
                &[Register::Reference(name)],
            )?;
            if owner == 0 {
                warn(self, id)?;
            }
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn null_and_descriptorless_binders_are_quiet_and_detached_descriptors_warn() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert_eq!(e.allow_blocking_local_binder(0).unwrap(), 0);
        let token = e.new_local_binder(0).unwrap();
        assert_eq!(e.allow_blocking_local_binder(token).unwrap(), token);
        assert!(e.main_log.records().is_empty());
        let name = e.new_string("android.os.IServiceManager").unwrap();
        let named = e.new_local_binder(name).unwrap();
        for _ in 0..2 {
            assert_eq!(e.allow_blocking_local_binder(named).unwrap(), named);
        }
        let hash = e.managed_identity_hash(named).unwrap();
        let expected = format!(
            "\x05Binder\0Unable to allow blocking on interface android.os.Binder@{hash:x}\0"
        );
        assert_eq!(e.main_log.records().len(), 2);
        for record in e.main_log.records() {
            assert_eq!(record, expected.as_bytes());
        }
    }

    #[test]
    fn attached_application_thread_does_not_trigger_a_warning() {
        let (mut e, thread, ..) = crate::java::application::context_fixture();
        let crate::java::values::Value::Reference(binder) = e.java_instances.values[&thread].fields
            [&(
                "android/app/ActivityThread".into(),
                "mAppThread".into(),
                "Landroid/app/ActivityThread$ApplicationThread;".into(),
            )]
        else {
            panic!()
        };
        let before = e.main_log.records().len();
        assert_eq!(e.allow_blocking_local_binder(binder).unwrap(), binder);
        assert_eq!(e.main_log.records().len(), before);
    }
}
