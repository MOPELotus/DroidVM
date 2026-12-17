//! Android 16 ArraySet.java:76–94,290–312 and WeakHashMap.java:142–246,271.
pub(in crate::java) mod array_set;
use super::{
    class_value::{new_default, store},
    finalizers::new_queue,
};
use crate::java::{arrays, classes, constructors::assign, fields::Operand, values::Value};
use crate::{Engine, Error};

const MAP: &str = "java/util/WeakHashMap";
const SET: &str = "android/util/ArraySet";
const ENTRY_ARRAY: &str = "[Ljava/util/WeakHashMap$Entry;";
const OBJ: &str = "Ljava/lang/Object;";
const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";
const EMPTY: &str = "libcore/util/EmptyArray";

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let names: &[&str] = match owner {
        MAP => &["NULL_KEY"],
        SET => &["sBaseCacheLock", "sTwiceBaseCacheLock"],
        _ => return Err(Error::JavaClassInitializationUnavailable(owner.into())),
    };
    for name in names {
        let id = new_default(e, owner, OBJ)?;
        store(e, owner, name, OBJ, Operand::Reference(id))?;
    }
    Ok(())
}

pub(in crate::java) fn empty(e: &mut Engine, id: u64, owner: &str) -> Result<(), Error> {
    match owner {
        SET => {
            classes::initialize_engine(e, EMPTY, e.current_tid)?;
            for (name, field, ty) in [
                ("INT", "mHashes", "[I"),
                ("OBJECT", "mArray", "[Ljava/lang/Object;"),
            ] {
                let value = e.java_methods.classes[EMPTY].fields[&(name.into(), ty.into())].clone();
                assign(e, id, SET, field, ty, value)?;
            }
            Ok(())
        }
        MAP => {
            let queue = new_queue(e)?;
            assign(e, id, MAP, "queue", QUEUE, Value::Reference(queue))?;
            classes::initialize_engine(e, "java/util/HashMap", e.current_tid)?;
            let table = arrays::allocate(e, MAP, ENTRY_ARRAY, 16)?;
            assign(e, id, MAP, "table", ENTRY_ARRAY, Value::Reference(table))?;
            assign(
                e,
                id,
                MAP,
                "loadFactor",
                "F",
                Value::FloatBits(0.75_f32.to_bits()),
            )?;
            assign(e, id, MAP, "threshold", "I", Value::Int(12))
        }
        _ => Err(Error::InvalidJavaObject(
            "unsupported resource collection".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sets_share_empty_arrays_while_weak_maps_own_tables_and_queues() {
        let mut e = Engine::new().unwrap();
        let mut pair =
            |owner| [0, 1].map(|_| new_default(&mut e, owner, &format!("L{owner};")).unwrap());
        let sets = pair(SET);
        let maps = pair(MAP);
        let field = |id, key: &str, ty: &str| {
            let obj = &e.java_instances.values[&id];
            obj.fields[&(obj.class.clone(), key.into(), ty.into())].clone()
        };
        for (name, ty) in [("mHashes", "[I"), ("mArray", "[Ljava/lang/Object;")] {
            let Value::Reference(array) = field(sets[0], name, ty) else {
                panic!()
            };
            assert_eq!(arrays::length(&e, array).unwrap(), 0);
            assert_eq!(field(sets[1], name, ty), Value::Reference(array));
        }
        assert_ne!(
            field(maps[0], "queue", QUEUE),
            field(maps[1], "queue", QUEUE)
        );
        assert_ne!(
            field(maps[0], "table", ENTRY_ARRAY),
            field(maps[1], "table", ENTRY_ARRAY)
        );
        for id in maps {
            let Value::Reference(table) = field(id, "table", ENTRY_ARRAY) else {
                panic!()
            };
            assert_eq!(arrays::length(&e, table).unwrap(), 16);
            assert_eq!(field(id, "threshold", "I"), Value::Int(12));
            assert_eq!(
                field(id, "loadFactor", "F"),
                Value::FloatBits(0.75_f32.to_bits())
            );
        }
    }
}
