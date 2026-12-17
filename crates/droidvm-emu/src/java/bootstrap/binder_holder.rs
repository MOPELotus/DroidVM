//! Android 16 Binder.java:128–137,732–735 and `android_util_Binder.cpp`:1230–1245.
//! VM-local holder lifetime before a native binder is requested. Opaque
//! identifiers are not executable or mapped as native C++ objects.
use super::class_value::store;
use crate::java::{classes, fields::Operand, values::Value};
use crate::{Engine, Error};
use std::collections::HashMap;

const OWNER: &str = "android/os/Binder$NoImagePreloadHolder";
const REG: &str = "Llibcore/util/NativeAllocationRegistry;";
const DESTROY: u64 = 0x001c_0000_0000_0000;
const MAX: u64 = (1 << 48) - 1;

#[derive(Clone, Debug, Default)]
pub(in crate::java) struct Holders {
    next: u64,
    active: HashMap<u64, (u64, u64)>,
    pub(super) context_object: Option<u64>,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid local Binder holder".into())
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let registry = e.new_boot_native_registry(DESTROY, 500)?;
    store(e, OWNER, "sRegistry", REG, Operand::Reference(registry))
}

impl Engine {
    pub(super) fn check_local_binder(&self, id: u64) -> Result<(), Error> {
        let instance = self
            .java_instances
            .values
            .get(&id)
            .filter(|v| v.construction == crate::java::instances::Construction::Complete)
            .ok_or_else(invalid)?;
        let &(token, _) = self
            .java_methods
            .binder_holders
            .active
            .get(&id)
            .ok_or_else(invalid)?;
        let field = ("android/os/Binder".into(), "mObject".into(), "J".into());
        if instance.fields.get(&field) != Some(&Value::Long(token as i64)) {
            return Err(invalid());
        }
        Ok(())
    }

    /// Allocate the local holder for a managed owner without exporting a
    /// binder or constructing any IPC endpoint.
    pub fn allocate_local_binder_holder(&mut self, owner: u64) -> Result<u64, Error> {
        if !self.java_instances.values.contains_key(&owner) {
            return Err(invalid());
        }
        let holders = &self.java_methods.binder_holders;
        if holders.next >= MAX || holders.active.contains_key(&owner) {
            return Err(invalid());
        }
        let serial = holders.next + 1;
        let token = DESTROY | serial;
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let Value::Reference(registry) =
            self.java_methods.classes[OWNER].fields[&("sRegistry".into(), REG.into())]
        else {
            return Err(invalid());
        };
        let runner = self.track_native_allocation(registry, owner, token)?;
        let holders = &mut self.java_methods.binder_holders;
        holders.next = serial;
        holders.active.insert(owner, (token, runner));
        Ok(token)
    }

    /// Explicit destruction of a matching, still-local holder.
    pub fn release_local_binder_holder(&mut self, owner: u64, token: u64) -> Result<(), Error> {
        let &(expected, runner) = self
            .java_methods
            .binder_holders
            .active
            .get(&owner)
            .ok_or_else(invalid)?;
        if token != expected {
            return Err(invalid());
        }
        if !self.release_native_allocation(runner, |free, ptr| {
            if (free, ptr) != (DESTROY, token) {
                return Err(invalid());
            }
            Ok(())
        })? {
            return Err(invalid());
        }
        self.java_methods.binder_holders.active.remove(&owner);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::new_default;
    #[test]
    fn local_holder_ownership_and_registry_lifetime_are_separate() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let [a, b] = [(); 2]
            .map(|()| new_default(&mut e, "java/lang/Object", "Ljava/lang/Object;").unwrap());
        assert!(e.allocate_local_binder_holder(0).is_err());
        assert_eq!(
            e.java_methods.classes[OWNER].state,
            classes::State::Uninitialized
        );
        let first = e.allocate_local_binder_holder(a).unwrap();
        let registry =
            e.java_methods.classes[OWNER].fields[&("sRegistry".into(), REG.into())].clone();
        let second = e.allocate_local_binder_holder(b).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("sRegistry".into(), REG.into())],
            registry
        );
        assert!(e.allocate_local_binder_holder(a).is_err());
        assert!(e.release_local_binder_holder(a, second).is_err());
        assert_eq!(e.registered_native_bytes(), 1000);
        e.release_local_binder_holder(a, first).unwrap();
        assert!(e.release_local_binder_holder(a, first).is_err());
        assert_eq!(e.registered_native_bytes(), 500);
        e.release_local_binder_holder(b, second).unwrap();
        assert_eq!(e.registered_native_bytes(), 0);
        assert!(e.java_methods.binder_holders.active.is_empty());
    }
}
