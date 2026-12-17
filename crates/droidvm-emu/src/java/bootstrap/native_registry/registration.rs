//! NativeAllocationRegistry.java:294–307,335–338 and WeakHashMap.java:308–323,459–480.
//! Only fresh boot registries with a null map value, before GC.
use super::{MAP, OWNER};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    monitor,
    values::Value,
};
use crate::{Engine, Error};

use super::super::weak_map::{insert_fresh, invalid};

fn track(e: &mut Engine, id: u64) -> Result<(), Error> {
    let Value::Reference(map) =
        e.java_methods.classes[OWNER].fields[&("registries".into(), MAP.into())]
    else {
        return Err(invalid());
    };
    insert_fresh(e, map, id, 0)
}

impl Engine {
    /// Construct a boot-loader registry for a guest deallocator address.
    /// This records metadata only. It never invokes a guest or host function.
    pub fn new_boot_native_registry(
        &mut self,
        free_function: u64,
        size: i64,
    ) -> Result<u64, Error> {
        self.new_encoded_registry(free_function, if size == 0 { 1 } else { size & !1 })
    }

    // NativeAllocationRegistry.java:82–85,204–207,302. The two-argument
    // createMalloced overload uses DEFAULT_SIZE, unlike the legacy constructor.
    pub(in crate::java) fn new_malloced_registry(
        &mut self,
        free_function: u64,
    ) -> Result<u64, Error> {
        const DEFAULT_SIZE: i64 = 98;
        self.new_encoded_registry(free_function, DEFAULT_SIZE | 1)
    }

    fn new_encoded_registry(&mut self, free_function: u64, size: i64) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if size < 0 {
            return Err(Error::InvalidJavaObject(
                "negative native allocation size".into(),
            ));
        }
        let mirror = self.intern_class(OWNER)?;
        let loader = self.boot_class_loader()?;
        construct(self, &[OWNER], |e, id, _| {
            assign(
                e,
                id,
                OWNER,
                "clazz",
                "Ljava/lang/Class;",
                Value::Reference(mirror),
            )?;
            assign(
                e,
                id,
                OWNER,
                "classLoader",
                "Ljava/lang/ClassLoader;",
                Value::Reference(loader),
            )?;
            assign(
                e,
                id,
                OWNER,
                "freeFunction",
                "J",
                Value::Long(free_function as i64),
            )?;
            assign(e, id, OWNER, "size", "J", Value::Long(size))?;
            monitor::synchronized(e, mirror, |e| track(e, id))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        arrays,
        bootstrap::weak_map::{get, QUEUE, REF},
    };
    #[test]
    fn boot_registry_reverses_collision_chain_on_thirteenth_registration() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert!(e.new_boot_native_registry(123, -1).is_err());
        let Value::Reference(map) =
            e.java_methods.classes[OWNER].fields[&("registries".into(), MAP.into())]
        else {
            panic!()
        };
        let Value::Reference(table) =
            get(&e, map, "table", "[Ljava/util/WeakHashMap$Entry;").unwrap()
        else {
            panic!()
        };
        let queue = get(&e, map, "queue", QUEUE).unwrap();
        let mut previous = 0;
        let mut entries = Vec::new();
        for i in 0..12 {
            e.java_methods.next_hash = Some(7);
            let id = e.new_boot_native_registry(123, i).unwrap();
            assert_eq!(
                get(&e, id, "size", "J").unwrap(),
                Value::Long(if i == 0 { 1 } else { i & !1 })
            );
            assert_eq!(get(&e, id, "counter", "I").unwrap(), Value::Int(0));
            let entry = arrays::get_reference(&e, table, 7).unwrap();
            assert_eq!(
                get(&e, entry, "next", "Ljava/util/WeakHashMap$Entry;").unwrap(),
                Value::Reference(previous)
            );
            let fields = &e.java_instances.values[&entry].fields;
            assert_eq!(fields[&(REF.into(), "queue".into(), QUEUE.into())], queue);
            assert_eq!(
                fields[&(REF.into(), "referent".into(), "Ljava/lang/Object;".into())],
                Value::Reference(id)
            );
            entries.push(entry);
            previous = entry;
        }
        e.java_methods.next_hash = Some(7);
        let last = e.new_boot_native_registry(123, 500).unwrap();
        assert_eq!(get(&e, map, "size", "I").unwrap(), Value::Int(13));
        assert_eq!(get(&e, map, "modCount", "I").unwrap(), Value::Int(13));
        assert_eq!(get(&e, map, "threshold", "I").unwrap(), Value::Int(24));
        assert_eq!(arrays::get_reference(&e, table, 7).unwrap(), 0);
        let Value::Reference(grown) =
            get(&e, map, "table", "[Ljava/util/WeakHashMap$Entry;").unwrap()
        else {
            panic!()
        };
        assert_eq!(arrays::length(&e, grown).unwrap(), 32);
        let mut entry = arrays::get_reference(&e, grown, 7).unwrap();
        for expected in entries {
            assert_eq!(entry, expected);
            let Value::Reference(next) =
                get(&e, entry, "next", "Ljava/util/WeakHashMap$Entry;").unwrap()
            else {
                panic!()
            };
            entry = next;
        }
        let fields = &e.java_instances.values[&entry].fields;
        assert_eq!(
            fields[&(REF.into(), "referent".into(), "Ljava/lang/Object;".into())],
            Value::Reference(last)
        );
        assert_eq!(
            get(&e, entry, "next", "Ljava/util/WeakHashMap$Entry;").unwrap(),
            Value::Reference(0)
        );
    }
}
