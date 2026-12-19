//! Android 16 ActivityThread.java:373–380,4964. No process publication.
mod create_service;
mod instance;
use super::class_value::store;
use crate::java::fields::Operand;
use crate::{Engine, Error};

const OWNER: &str = "android/app/ActivityThread";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let enabled = e
        .java_methods
        .debug_store_enabled
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(OWNER.into()))?;
    store(
        e,
        OWNER,
        "DEBUG_STORE_ENABLED",
        "Z",
        Operand::Word(u32::from(enabled)),
    )?;
    let timeout = 2000_i32.wrapping_mul(e.hardware_timeout_multiplier()?);
    store(
        e,
        OWNER,
        "LONG_MESSAGE_THRESHOLD_MS",
        "J",
        Operand::Wide(i64::from(timeout) as u64),
    )?;
    let local = e.new_thread_local()?;
    store(
        e,
        OWNER,
        "sCurrentBroadcastIntent",
        "Ljava/lang/ThreadLocal;",
        Operand::Reference(local),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes::initialize_engine, values::Value};
    #[test]
    fn startup_inputs_are_required_and_initialization_does_not_attach() {
        let mut e = Engine::new().unwrap();
        assert!(initialize_engine(&mut e, OWNER, 1).is_err());
        let mut e = Engine::new().unwrap();
        e.configure_debug_store_enabled(false).unwrap();
        assert!(initialize_engine(&mut e, OWNER, 1).is_err());
        for multiplier in [1, i32::MAX] {
            let mut e = Engine::new().unwrap();
            e.configure_debug_store_enabled(true).unwrap();
            e.configure_hardware_timeout(Some(multiplier)).unwrap();
            initialize_engine(&mut e, OWNER, 1).unwrap();
            let fields = &e.java_methods.classes[OWNER].fields;
            let get = |key: &str, ty: &str| &fields[&(key.into(), ty.into())];
            assert_eq!(get("DEBUG_STORE_ENABLED", "Z"), &Value::Boolean(true));
            assert_eq!(
                get("LONG_MESSAGE_THRESHOLD_MS", "J"),
                &Value::Long(i64::from(2000_i32.wrapping_mul(multiplier)))
            );
            assert_eq!(
                get("sCurrentActivityThread", "Landroid/app/ActivityThread;"),
                &Value::Reference(0)
            );
            assert_eq!(
                get("sMainThreadHandler", "Landroid/os/Handler;"),
                &Value::Reference(0)
            );
            let Value::Reference(local) = get("sCurrentBroadcastIntent", "Ljava/lang/ThreadLocal;")
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[local].class,
                "java/lang/ThreadLocal"
            );
        }
    }
}
