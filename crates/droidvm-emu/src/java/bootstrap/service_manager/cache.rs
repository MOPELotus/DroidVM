//! Android 16 ActivityThread.java:1334–1358 and ServiceManager.java:405–410.
//! The process receives a map of local guest Binder references. No driver,
//! remote transaction or package permission is implied by a cached entry.
use super::{array_map, classes, system_clock, Engine, Error, Value, MAP, OWNER};
use crate::java::{assignability, constructors::throwable};
use crate::strings;
use std::collections::HashSet;

fn cache(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    match e.java_methods.classes[OWNER]
        .fields
        .get(&("sCache".into(), MAP.into()))
    {
        Some(&Value::Reference(id)) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaObject(
            "missing ServiceManager cache".into(),
        )),
    }
}

fn local(e: &mut Engine, binder: u64) -> Result<(), Error> {
    e.check_local_binder(binder)?;
    if !assignability::reference(e, binder, "Landroid/os/IBinder;")? {
        return Err(Error::InvalidJavaObject("invalid service Binder".into()));
    }
    Ok(())
}

impl Engine {
    /// Supply the entries of the startup service map as guest String and
    /// local `IBinder` references. A zero Binder denotes a null map value.
    /// Names must be unique by String equality, as in a Java Map.
    pub fn init_binder_service_cache(&mut self, services: &[(u64, u64)]) -> Result<(), Error> {
        let id = cache(self)?;
        if array_map::size(self, id)? != 0 {
            let object = throwable::construct_native(
                self,
                throwable::ILLEGAL_STATE,
                throwable::Message::Text("setServiceCache may only be called once"),
            )?;
            return Err(Error::UncaughtJavaException { object });
        }
        let mut names = HashSet::new();
        let mut entries = Vec::with_capacity(services.len());
        for &(key, binder) in services {
            if !names.insert(strings::contents(self, key)?) {
                return Err(Error::InvalidJavaObject("duplicate service map key".into()));
            }
            if binder != 0 {
                local(self, binder)?;
            }
            entries.push((strings::hash_code(self, key)? as i32, key, binder));
        }
        array_map::string_entries(self, id, entries)
    }

    /// `ServiceManager.getService` for a guest String. A cached local object
    /// is returned verbatim. Cache misses require the Binder context object.
    pub fn service_manager_get_service(&mut self, name: u64) -> Result<u64, Error> {
        let id = cache(self)?;
        let binder = array_map::lookup_string(self, id, name)?;
        if binder != 0 {
            local(self, binder)?;
            return Ok(binder);
        }
        // ServiceManager.java:149–157,169–180,426–430 and StatLogger.java:93–95.
        // rawGetService samples time before asking for the service manager.
        let _start_us = system_clock::sample_engine(self, "uptimeNanos")? / 1000;
        let context = self.binder_context_object()?;
        let _remote = self.allow_blocking_local_binder(context)?;
        Err(Error::JavaLinkingUnavailable(
            "ServiceManager.getService requires ServiceManagerNative.asInterface".into(),
        ))
    }
}

#[cfg(test)]
mod tests;
