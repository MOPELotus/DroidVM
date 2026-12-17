//! Android 16 ServiceManager.java:149–157 and ServiceManagerNative.java:27–55,
//! 141–146. An attached local interface on the context object does not
//! replace the native backend obtained inside the Java proxy constructor.
use super::{assign, classes, construct, Engine, Error, Value, OWNER};
use crate::java::{
    assignability,
    fields::{self, Operand},
};
use droidvm_apk::dex::MemberReference;

const NATIVE: &str = "android/os/ServiceManagerNative";
const PROXY: &str = "android/os/ServiceManagerProxy";
const INTERFACE: &str = "Landroid/os/IServiceManager;";

fn as_interface(e: &mut Engine, remote: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, NATIVE, e.current_tid)?;
    if remote == 0 {
        return Ok(0);
    }
    construct(e, &[PROXY], |e, id, class| {
        assign(
            e,
            id,
            class,
            "mRemote",
            "Landroid/os/IBinder;",
            Value::Reference(remote),
        )?;
        // android_os_ServiceManagerNative.cpp:23–27, IServiceManagerFFI.cpp:23–24,
        // BackendUnifiedServiceManager.cpp:478–519 and its header:119.
        // The Java proxy obtains a native BnServiceManager, not mRemote.
        // Android's out-of-process branch waits for servicemanager.ready
        // before obtaining the context object again. The guest has no
        // backend or property waiter. Never wait on the host's services.
        Err(Error::JavaLinkingUnavailable("ServiceManagerProxy.getNativeServiceManager() requires a guest BackendUnifiedServiceManager".into()))
    })
}

pub(super) fn manager(e: &mut Engine) -> Result<u64, Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: "sServiceManager".into(),
        descriptor: INTERFACE.into(),
    };
    match fields::read(e, OWNER, &field, 2)? {
        Operand::Reference(0) => {
            let context = e.binder_context_object()?;
            let remote = e.allow_blocking_local_binder(context)?;
            let manager = as_interface(e, remote)?;
            fields::write(
                e,
                OWNER,
                "getIServiceManager",
                &field,
                2,
                Operand::Reference(manager),
            )?;
            Ok(manager)
        }
        Operand::Reference(id) if assignability::reference(e, id, INTERFACE)? => Ok(id),
        _ => Err(Error::InvalidJavaField(field.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes::State;

    #[test]
    fn null_input_does_not_allocate_or_initialize_the_proxy() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert_eq!(as_interface(&mut e, 0).unwrap(), 0);
        assert_eq!(e.java_methods.classes[NATIVE].state, State::Initialized);
        assert_eq!(e.java_methods.classes[PROXY].state, State::Uninitialized);
    }

    #[test]
    fn missing_native_backend_does_not_publish_or_retain_a_partial_proxy() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let context = e.new_local_binder(0).unwrap();
        e.configure_binder_context_object(context).unwrap();
        let activity = e.new_string("activity").unwrap();
        for _ in 0..2 {
            let Err(Error::JavaLinkingUnavailable(reason)) =
                e.service_manager_get_service(activity)
            else {
                panic!()
            };
            assert!(
                reason.contains("ServiceManagerProxy.getNativeServiceManager()"),
                "{reason}"
            );
            assert_eq!(e.java_methods.classes[PROXY].state, State::Initialized);
            assert_eq!(
                e.java_methods.classes[OWNER].fields[&("sServiceManager".into(), INTERFACE.into())],
                Value::Reference(0)
            );
            assert!(!e
                .java_instances
                .values
                .values()
                .any(|instance| instance.class == PROXY));
        }
        let cached = e.new_local_binder(0).unwrap();
        e.init_binder_service_cache(&[(activity, cached)]).unwrap();
        assert_eq!(e.service_manager_get_service(activity).unwrap(), cached);
    }
}
