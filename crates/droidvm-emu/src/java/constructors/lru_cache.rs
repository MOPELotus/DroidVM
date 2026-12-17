//! Android 16 LruCache.java:84–90, LinkedHashMap.java:348–351,512–517
//! and HashMap.java:376–381,444–478.
use super::{assign, class_value::construct, hash_map, invalid, linked_hash_map, throwable, Value};
use crate::{Engine, Error};

pub(in crate::java) const OWNER: &str = "android/util/LruCache";
const MAP: &str = "Ljava/util/LinkedHashMap;";
const HASH: &str = "java/util/HashMap";
const LINKED: &str = "java/util/LinkedHashMap";

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Int(size)) = arg else {
        return Err(invalid("expected LruCache capacity"));
    };
    if size <= 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "maxSize <= 0")?,
        });
    }
    assign(e, id, OWNER, "maxSize", "I", Value::Int(size))?;
    let map = construct(
        e,
        &["java/util/AbstractMap", HASH, LINKED],
        |e, obj, owner| match owner {
            "java/util/AbstractMap" => Ok(()),
            HASH => hash_map(e, obj, Some(&Value::Int(0))),
            LINKED => linked_hash_map(e, obj, owner, true),
            _ => Err(invalid("unexpected LruCache backing map superclass")),
        },
    )?;
    assign(e, id, OWNER, "map", MAP, Value::Reference(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        constructors::invoke_with_int,
        instances::{self, Construction},
    };
    use droidvm_apk::dex::MemberReference;

    fn create(e: &mut Engine, size: i32) -> Result<u64, Error> {
        let ctor = MemberReference {
            owner: format!("L{OWNER};"),
            name: "<init>".into(),
            descriptor: "(I)V".into(),
        };
        let id = instances::allocate(e, OWNER, &ctor.owner)?;
        assert!(invoke_with_int(e, &ctor, id, size)?);
        Ok(id)
    }

    #[test]
    fn fresh_caches_have_lazy_access_ordered_maps_and_distinct_capacities() {
        let mut e = Engine::new().unwrap();
        let mut previous = 0;
        for size in [1, 25] {
            let id = create(&mut e, size).unwrap();
            let cache = &e.java_instances.values[&id];
            assert_eq!(cache.construction, Construction::Complete);
            let field = |name: &str, ty: &str| {
                cache.fields[&(OWNER.into(), name.into(), ty.into())].clone()
            };
            assert_eq!(field("maxSize", "I"), Value::Int(size));
            assert_eq!(field("size", "I"), Value::Int(0));
            let Value::Reference(map) = field("map", MAP) else {
                panic!()
            };
            assert_ne!(map, previous);
            previous = map;
            let obj = &e.java_instances.values[&map];
            assert_eq!(obj.construction, Construction::Complete);
            let get = |owner: &str, name: &str, ty: &str| {
                obj.fields[&(owner.into(), name.into(), ty.into())].clone()
            };
            assert_eq!(get(LINKED, "accessOrder", "Z"), Value::Boolean(true));
            assert_eq!(get(HASH, "threshold", "I"), Value::Int(1));
            assert_eq!(
                get(HASH, "loadFactor", "F"),
                Value::FloatBits(0.75_f32.to_bits())
            );
            assert_eq!(
                get(HASH, "table", "[Ljava/util/HashMap$Node;"),
                Value::Reference(0)
            );
        }
    }

    #[test]
    fn nonpositive_capacity_throws_before_allocating_a_map() {
        let mut e = Engine::new().unwrap();
        for size in [0, -1] {
            let Err(Error::UncaughtJavaException { object }) = create(&mut e, size) else {
                panic!()
            };
            let ex = &e.java_instances.values[&object];
            assert_eq!(ex.class, "java/lang/IllegalArgumentException");
            let Value::Reference(msg) = ex.fields[&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!()
            };
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, msg).unwrap()).unwrap(),
                "maxSize <= 0"
            );
            assert!(!e
                .java_instances
                .values
                .values()
                .any(|obj| obj.class == LINKED));
        }
    }
}
