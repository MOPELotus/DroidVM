//! Android 16 NativeAllocationRegistry.java:94,340–350.
use super::{
    class_value::{new_default, store},
    invoke,
};
use crate::java::{classes::State, fields::Operand};
use crate::{Engine, Error};

const OWNER: &str = "libcore/util/NativeAllocationRegistry";
const HANDLE: &str = "Ljava/lang/invoke/VarHandle;";
const MAP: &str = "Ljava/util/Map;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let class = &e.java_methods.classes[OWNER];
    if class.source.is_some() || class.state != State::Initializing(e.current_tid) {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    let map = new_default(e, OWNER, "Ljava/util/WeakHashMap;")?;
    store(e, OWNER, "registries", MAP, Operand::Reference(map))?;
    let lookup = invoke::caller_lookup(e, OWNER)?;
    let counter = invoke::find_field_handle(e, lookup, OWNER, "counter", "I")?;
    store(e, OWNER, "COUNTER", HANDLE, Operand::Reference(counter))
}

mod allocation;
mod registration;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};

    #[test]
    fn registry_counter_requires_the_matching_receiver_and_binding() {
        use crate::java::atomic::add_bound_int;
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let id = e.new_boot_native_registry(123, 500).unwrap();
        assert!(add_bound_int(&mut e, OWNER, "COUNTER", "size", id, 1).is_err());
        assert!(add_bound_int(&mut e, OWNER, "COUNTER", "counter", 0, 1).is_err());
        assert_eq!(
            add_bound_int(&mut e, OWNER, "COUNTER", "counter", id, 1).unwrap(),
            0
        );
        assert_eq!(
            add_bound_int(&mut e, OWNER, "COUNTER", "counter", id, -1).unwrap(),
            1
        );
    }

    #[test]
    fn registry_clinit_binds_private_counter_and_owns_a_weak_map() {
        let mut e = Engine::new().unwrap();
        assert!(initialize(&mut e).is_err());
        let field = |e: &Engine, key: &str, ty: &str| {
            let Value::Reference(id) =
                e.java_methods.classes[OWNER].fields[&(key.into(), ty.into())]
            else {
                panic!()
            };
            id
        };
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let counter = field(&e, "COUNTER", HANDLE);
        let binding = &e.java_methods.field_handles[&counter];
        assert_eq!(binding.owner, OWNER);
        assert_eq!(binding.name, "counter");
        assert_eq!(binding.descriptor, "I");
        let map = field(&e, "registries", MAP);
        assert_eq!(e.java_instances.values[&map].class, "java/util/WeakHashMap");
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(counter, field(&e, "COUNTER", HANDLE));
        assert_eq!(map, field(&e, "registries", MAP));
    }
}
