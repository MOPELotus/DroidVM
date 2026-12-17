//! Resources.java:138–195; Collections.java:2345,2477,5996.
mod instance;
use super::{class_value::store, new_default};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const OWNER: &str = "android/content/res/Resources";
const OBJ: &str = "Ljava/lang/Object;";
const SET: &str = "Ljava/util/Set;";
const MAP: &str = "Ljava/util/WeakHashMap;";
const KEYS: &str = "java/util/WeakHashMap$KeySet";
const BACKING: &str = "java/util/Collections$SetFromMap";
const COLLECTION: &str = "java/util/Collections$SynchronizedCollection";
const SYNC: &str = "java/util/Collections$SynchronizedSet";
const ABSTRACT: &str = "java/util/AbstractCollection";
const ABSTRACT_SET: &str = "java/util/AbstractSet";

fn history(e: &mut Engine) -> Result<u64, Error> {
    let map = new_default(e, OWNER, MAP)?;
    classes::initialize_engine(e, "java/util/Collections", e.current_tid)?;
    let set = construct(e, &[ABSTRACT, ABSTRACT_SET, BACKING], |e, id, c| {
        if c == BACKING {
            assign(e, id, c, "m", "Ljava/util/Map;", Value::Reference(map))?;
            let keys = construct(e, &[ABSTRACT, ABSTRACT_SET, KEYS], |e, key, owner| {
                if owner == KEYS {
                    assign(e, key, owner, "this$0", MAP, Value::Reference(map))?;
                }
                Ok(())
            })?;
            assign(
                e,
                map,
                "java/util/AbstractMap",
                "keySet",
                SET,
                Value::Reference(keys),
            )?;
            assign(e, id, c, "s", SET, Value::Reference(keys))?;
        }
        Ok(())
    })?;
    construct(e, &[COLLECTION, SYNC], |e, id, c| {
        if c == COLLECTION {
            assign(
                e,
                id,
                c,
                "c",
                "Ljava/util/Collection;",
                Value::Reference(set),
            )?;
            assign(e, id, c, "mutex", OBJ, Value::Reference(id))?;
        }
        Ok(())
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJ)?;
    store(e, OWNER, "sSync", OBJ, Operand::Reference(lock))?;
    let set = history(e)?;
    store(e, OWNER, "sResourcesHistory", SET, Operand::Reference(set))
}

#[test]
fn history_reuses_the_map_key_view_and_synchronizes_on_its_wrapper() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let fields = &e.java_methods.classes[OWNER].fields;
    let Value::Reference(wrapper) = fields[&("sResourcesHistory".into(), SET.into())] else {
        panic!()
    };
    let get = |id, owner: &str, name: &str, ty: &str| {
        let Value::Reference(value) =
            e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    };
    assert_eq!(get(wrapper, COLLECTION, "mutex", OBJ), wrapper);
    let set = get(wrapper, COLLECTION, "c", "Ljava/util/Collection;");
    let map = get(set, BACKING, "m", "Ljava/util/Map;");
    let keys = get(set, BACKING, "s", SET);
    assert_eq!(get(map, "java/util/AbstractMap", "keySet", SET), keys);
    assert_eq!(get(keys, KEYS, "this$0", MAP), map);
    assert_ne!(
        fields[&("sSync".into(), OBJ.into())],
        Value::Reference(wrapper)
    );
    assert_eq!(
        fields[&("mSystem".into(), "Landroid/content/res/Resources;".into())],
        Value::Reference(0)
    );
}
