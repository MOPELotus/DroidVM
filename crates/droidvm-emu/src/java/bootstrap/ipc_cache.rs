//! Android 16 PropertyInvalidatedCache.java:201–225,279–361,1183–1202.
mod current;
pub(in crate::java::bootstrap) mod user_profile_cache;
use super::{class_value::store, new_default};
use crate::java::{arrays, classes::State, fields::Operand};
use crate::{Engine, Error};

const PIC: &str = "android/app/PropertyInvalidatedCache";
const OBJECT: &str = "Ljava/lang/Object;";
const STRINGS: &str = "[Ljava/lang/String;";
const HANDLERS: &str = "Ljava/util/concurrent/ConcurrentHashMap;";
const DISABLED: &str = "Ljava/util/HashSet;";
const CACHES: &str = "Ljava/util/WeakHashMap;";

/// Guest aconfig values read by Android's property caches. A missing value is
/// only an error if the guest reaches the corresponding flag read.
#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IpcCacheFlags {
    pub application_shared_memory_enabled: Option<bool>,
    pub pic_uses_shared_memory: Option<bool>,
    pub pic_isolate_cache_by_uid: Option<bool>,
    pub pic_isolated_cache_statistics: Option<bool>,
}

impl Engine {
    /// Bind the read-only build flags before the first property cache initializes.
    pub fn configure_ipc_cache_flags(&mut self, flags: IpcCacheFlags) -> Result<(), Error> {
        if self.java_methods.ipc_cache_flags.is_some()
            || self.java_methods.classes[PIC].state != State::Uninitialized
        {
            return Err(Error::DeviceProfile(
                "IPC cache flags already bound or in use".into(),
            ));
        }
        self.java_methods.ipc_cache_flags = Some(flags);
        Ok(())
    }
}

fn required(flag: Option<bool>, name: &str) -> Result<bool, Error> {
    flag.ok_or_else(|| Error::DeviceProfile(format!("missing IPC cache flag {name}")))
}

fn string_array(e: &mut Engine, field: &str, names: &[&str]) -> Result<(), Error> {
    let id = arrays::allocate(e, PIC, STRINGS, names.len() as i32)?;
    for (index, name) in names.iter().enumerate() {
        let value = e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())?;
        arrays::put_reference(e, id, index as i32, value)?;
    }
    store(e, PIC, field, STRINGS, Operand::Reference(id))
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let flags = e.java_methods.ipc_cache_flags.unwrap_or_default();
    let shared = required(
        flags.application_shared_memory_enabled,
        "application_shared_memory_enabled",
    )? && required(flags.pic_uses_shared_memory, "pic_uses_shared_memory")?;
    string_array(
        e,
        "sValidModule",
        &["system_server", "bluetooth", "telephony", "test"],
    )?;
    string_array(
        e,
        "sValidKeyPrefix",
        &[
            "cache_key.system_server.",
            "cache_key.bluetooth.",
            "cache_key.telephony.",
            "cache_key.test.",
        ],
    )?;
    string_array(e, "sNonceName", &["unset", "disabled", "corked", "bypass"])?;
    for (field, ty) in [
        ("sCorkLock", OBJECT),
        ("sGlobalLock", OBJECT),
        ("sDisabledKeys", DISABLED),
        ("sCaches", CACHES),
    ] {
        let id = new_default(e, PIC, ty)?;
        store(e, PIC, field, ty, Operand::Reference(id))?;
    }
    store(e, PIC, "sEnabled", "Z", Operand::Word(1))?;
    let handlers = new_default(e, PIC, HANDLERS)?;
    store(e, PIC, "sHandlers", HANDLERS, Operand::Reference(handlers))?;
    store(
        e,
        PIC,
        "sSharedMemoryAvailable",
        "Z",
        Operand::Word(u32::from(shared)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::concurrent_map::tests::fixture;
    use crate::java::{classes, values::Value};
    const IPC: &str = "android/os/IpcDataCache";

    #[test]
    fn query_handler_does_not_initialize_its_enclosing_class() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, "android/os/IpcDataCache$QueryHandler", 1).unwrap();
        assert_eq!(
            e.java_methods.classes["android/app/PropertyInvalidatedCache$QueryHandler"].state,
            State::Initialized
        );
        for owner in [PIC, IPC] {
            assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
        }
    }

    #[test]
    fn missing_build_flags_are_not_inferred_from_the_host() {
        for first in [None, Some(true)] {
            let mut e = fixture();
            if first.is_some() {
                e.configure_ipc_cache_flags(IpcCacheFlags {
                    application_shared_memory_enabled: first,
                    ..Default::default()
                })
                .unwrap();
            }
            assert!(classes::initialize_engine(&mut e, IPC, 1).is_err());
            assert_eq!(
                e.java_methods.classes[PIC].fields[&("sHandlers".into(), HANDLERS.into())],
                Value::Reference(0)
            );
        }
    }

    #[test]
    fn initializes_constants_locks_and_maps_once_with_short_circuit_flags() {
        for (enabled, uses, expected) in [
            (false, None, false),
            (true, Some(false), false),
            (true, Some(true), true),
        ] {
            let mut e = fixture();
            let flags = IpcCacheFlags {
                application_shared_memory_enabled: Some(enabled),
                pic_uses_shared_memory: uses,
                ..Default::default()
            };
            e.configure_ipc_cache_flags(flags).unwrap();
            classes::initialize_engine(&mut e, IPC, 1).unwrap();
            assert!(e.configure_ipc_cache_flags(flags).is_err());
            let fields = &e.java_methods.classes[PIC].fields;
            for (name, val) in [
                ("sEnabled", true),
                ("sTestMode", false),
                ("sSharedMemoryAvailable", expected),
            ] {
                assert_eq!(fields[&(name.into(), "Z".into())], Value::Boolean(val));
            }
            let read = |name: &str, ty: &str| {
                let Value::Reference(id) = fields[&(name.into(), ty.into())] else {
                    panic!()
                };
                assert_ne!(id, 0);
                id
            };
            assert_ne!(read("sCorkLock", OBJECT), read("sGlobalLock", OBJECT));
            for (name, ty) in [
                ("sDisabledKeys", DISABLED),
                ("sCaches", CACHES),
                ("sHandlers", HANDLERS),
            ] {
                let id = read(name, ty);
                assert_eq!(e.java_instances.values[&id].class, &ty[1..ty.len() - 1]);
            }
            let names = read("sValidModule", STRINGS);
            for name in ["sValidModule", "sValidKeyPrefix", "sNonceName"] {
                assert_eq!(arrays::length(&e, read(name, STRINGS)).unwrap(), 4);
            }
            let module = ("MODULE_SYSTEM".into(), "Ljava/lang/String;".into());
            assert_eq!(
                fields[&module],
                Value::Reference(arrays::get_reference(&e, names, 0).unwrap())
            );
            assert_eq!(e.java_methods.classes[IPC].fields[&module], fields[&module]);
            let count = e.java_instances.values.len();
            classes::initialize_engine(&mut e, PIC, 1).unwrap();
            assert_eq!(e.java_instances.values.len(), count);
        }
    }
}
