//! Android 16 ClassLoader.java and Collections.SynchronizedMap.
use super::{assign, bootstrap, invalid, Value};
use crate::java::{assignability, bootstrap::new_default, classes, instances};
use crate::{Engine, Error};

pub(super) const CLASS: &str = "java/lang/ClassLoader";
pub(super) const BOOT: &str = "java/lang/BootClassLoader";
pub(super) const PARENT_CTOR: &str = "(Ljava/lang/ClassLoader;)V";
pub(super) const SYNC: &str = "java/util/Collections$SynchronizedMap";
pub(super) const MAP: &str = "Ljava/util/Map;";
const HASH: &str = "Ljava/util/HashMap;";
const PARENT: &str = "Ljava/lang/ClassLoader;";

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let Some(Value::Reference(parent)) = arg else {
        return Err(invalid("expected parent loader"));
    };
    let parent = *parent;
    if !assignability::reference(e, parent, PARENT)? {
        return Err(invalid("invalid parent class loader"));
    }
    let proxy = new_default(e, CLASS, HASH)?;
    assign(e, id, CLASS, "proxyCache", MAP, Value::Reference(proxy))?;
    let backing = new_default(e, CLASS, HASH)?;
    classes::initialize_engine(e, "java/util/Collections", e.current_tid)?;
    let packages = instances::allocate(
        e,
        "java/util/Collections",
        "Ljava/util/Collections$SynchronizedMap;",
    )?;
    bootstrap(
        e,
        packages,
        SYNC,
        &[
            ("m", MAP, Value::Reference(backing)),
            ("mutex", "Ljava/lang/Object;", Value::Reference(packages)),
        ],
    )?;
    assign(e, id, CLASS, "packages", MAP, Value::Reference(packages))?;
    assign(
        e,
        id,
        CLASS,
        "name",
        "Ljava/lang/String;",
        Value::Reference(0),
    )?;
    assign(e, id, CLASS, "parent", PARENT, Value::Reference(parent))
}

use crate::java::{
    fields::{self, Operand},
    monitor,
};
use droidvm_apk::dex::MemberReference;

impl Engine {
    /// Java `BootClassLoader.getInstance()`. ART uses a null loader for boot
    /// class resolution, separately from this Java object.
    pub fn boot_class_loader(&mut self) -> Result<u64, Error> {
        let field = MemberReference {
            owner: format!("L{BOOT};"),
            name: "instance".into(),
            descriptor: format!("L{BOOT};"),
        };
        let read = |e: &mut Engine| match fields::read(e, BOOT, &field, 2)? {
            Operand::Reference(0) => Ok(None),
            Operand::Reference(id)
                if e.java_instances.values.get(&id).is_some_and(|o| {
                    o.class == BOOT && o.construction == instances::Construction::Complete
                }) =>
            {
                Ok(Some(id))
            }
            _ => Err(invalid("invalid BootClassLoader singleton")),
        };
        if let Some(id) = read(self)? {
            return Ok(id);
        }
        let mirror = self.intern_class(BOOT)?;
        // Synchronous host-side section with no guest scheduling point.
        monitor::check_synchronized(self, mirror)?;
        if let Some(id) = read(self)? {
            return Ok(id);
        }
        let id = new_default(self, BOOT, &field.descriptor)?;
        fields::write(self, BOOT, "getInstance", &field, 2, Operand::Reference(id))?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_package_map_never_publishes_a_partial_loader() {
        let mut e = Engine::new().unwrap();
        e.java_methods.classes.remove(SYNC);
        assert!(e.boot_class_loader().is_err());
        let key = ("instance".into(), format!("L{BOOT};"));
        assert_eq!(
            e.java_methods.classes[BOOT].fields[&key],
            Value::Reference(0)
        );
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|o| o.class == BOOT && o.construction == instances::Construction::Complete));
    }

    #[test]
    fn boot_loader_lazy_instance_has_separate_proxy_and_package_maps() {
        let mut e = Engine::new().unwrap();
        assert_eq!(
            e.java_methods.classes[BOOT].state,
            classes::State::Uninitialized
        );
        let id = e.boot_class_loader().unwrap();
        assert_eq!(id, e.boot_class_loader().unwrap());
        let read = |id, owner: &str, name: &str, ty: &str| {
            let Value::Reference(r) =
                e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
            else {
                panic!()
            };
            r
        };
        assert_eq!(read(id, CLASS, "parent", PARENT), 0);
        assert_eq!(read(id, CLASS, "name", "Ljava/lang/String;"), 0);
        let proxy = read(id, CLASS, "proxyCache", MAP);
        let packages = read(id, CLASS, "packages", MAP);
        let backing = read(packages, SYNC, "m", MAP);
        assert_eq!(
            read(packages, SYNC, "mutex", "Ljava/lang/Object;"),
            packages
        );
        assert_ne!(proxy, backing);
        for map in [proxy, backing] {
            assert_eq!(e.java_instances.values[&map].class, "java/util/HashMap");
            assert_eq!(
                e.java_instances.values[&map].construction,
                instances::Construction::Complete
            );
        }
        for f in ["allocator", "classTable"] {
            assert_eq!(
                e.java_instances.values[&id].fields[&(CLASS.into(), f.into(), "J".into())],
                Value::Long(0)
            );
        }
    }
}
