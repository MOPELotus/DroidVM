//! Android 16 ConcurrentSkipListSet.java:107–115 and
//! ConcurrentSkipListMap.java:338–380,1072–1074,3424–3441.
use super::{class_value::store, invoke};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const SET: &str = "java/util/concurrent/ConcurrentSkipListSet";
const MAP: &str = "java/util/concurrent/ConcurrentSkipListMap";
const MAP_TYPE: &str = "Ljava/util/concurrent/ConcurrentNavigableMap;";
const NODE: &str = "java/util/concurrent/ConcurrentSkipListMap$Node";
const INDEX: &str = "java/util/concurrent/ConcurrentSkipListMap$Index";
const HANDLE: &str = "Ljava/lang/invoke/VarHandle;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lookup = invoke::caller_lookup(e, MAP)?;
    for (slot, owner, field, ty) in [
        (
            "HEAD",
            MAP,
            "head",
            "Ljava/util/concurrent/ConcurrentSkipListMap$Index;",
        ),
        (
            "ADDER",
            MAP,
            "adder",
            "Ljava/util/concurrent/atomic/LongAdder;",
        ),
        (
            "NEXT",
            NODE,
            "next",
            "Ljava/util/concurrent/ConcurrentSkipListMap$Node;",
        ),
        ("VAL", NODE, "val", "Ljava/lang/Object;"),
        (
            "RIGHT",
            INDEX,
            "right",
            "Ljava/util/concurrent/ConcurrentSkipListMap$Index;",
        ),
    ] {
        let handle = invoke::find_field_handle(e, lookup, owner, field, ty)?;
        store(e, MAP, slot, HANDLE, Operand::Reference(handle))?;
    }
    Ok(())
}

impl Engine {
    /// Construct a natural-order `ConcurrentSkipListSet` with its own empty map.
    /// Head and counter allocation are deferred until insertion.
    pub fn new_skip_list_set(&mut self) -> Result<u64, Error> {
        construct(
            self,
            &["java/util/AbstractCollection", "java/util/AbstractSet", SET],
            |e, id, owner| {
                if owner == SET {
                    let map = construct(e, &["java/util/AbstractMap", MAP], |e, obj, class| {
                        if class == MAP {
                            assign(
                                e,
                                obj,
                                MAP,
                                "comparator",
                                "Ljava/util/Comparator;",
                                Value::Reference(0),
                            )?;
                        }
                        Ok(())
                    })?;
                    assign(e, id, SET, "m", MAP_TYPE, Value::Reference(map))?;
                }
                Ok(())
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes::State, instances::Construction};
    #[test]
    fn empty_sets_have_distinct_maps_and_share_only_class_state() {
        let mut e = Engine::new().unwrap();
        let mut previous = 0;
        for _ in 0..2 {
            let id = e.new_skip_list_set().unwrap();
            let set = &e.java_instances.values[&id];
            assert_eq!(set.construction, Construction::Complete);
            assert!(set.constructed_owners.contains("java/util/AbstractSet"));
            let Value::Reference(map) = set.fields[&(SET.into(), "m".into(), MAP_TYPE.into())]
            else {
                panic!()
            };
            assert_ne!(map, previous);
            previous = map;
            let obj = &e.java_instances.values[&map];
            assert_eq!(obj.class, MAP);
            assert_eq!(obj.construction, Construction::Complete);
            assert!(obj.constructed_owners.contains("java/util/AbstractMap"));
            let fields = obj
                .fields
                .iter()
                .filter(|((class, _, _), _)| class == MAP || class == "java/util/AbstractMap");
            assert_eq!(fields.clone().count(), 9);
            for (_, value) in fields {
                assert_eq!(*value, Value::Reference(0));
            }
        }
        for owner in [MAP, SET, "java/util/NavigableSet", "java/util/NavigableMap"] {
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        }
        for owner in [NODE, INDEX, "java/util/concurrent/atomic/LongAdder"] {
            assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
        }
    }
    #[test]
    fn lookup_binds_fields_on_map_nodes_and_indices() {
        let mut e = Engine::new().unwrap();
        e.new_skip_list_set().unwrap();
        for (slot, owner, field, flags) in [
            ("HEAD", MAP, "head", 130),
            ("ADDER", MAP, "adder", 130),
            ("NEXT", NODE, "next", 0),
            ("VAL", NODE, "val", 0),
            ("RIGHT", INDEX, "right", 0),
        ] {
            let Value::Reference(id) =
                e.java_methods.classes[MAP].fields[&(slot.into(), HANDLE.into())]
            else {
                panic!()
            };
            let binding = &e.java_methods.field_handles[&id];
            assert_eq!(binding.owner, owner);
            assert_eq!(binding.name, field);
            assert_eq!(binding.access_flags, flags);
            assert_eq!(binding.coordinate, e.classes[owner]);
        }
    }
}
