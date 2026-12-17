//! Android 16 ArrayMap.java:89–125,218–280,327–353.
//! Empty map construction and class keys used during package initialization.
mod cache;
mod class_keys;
use super::{class_value::store, new_default};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    monitor,
    values::Value,
};
use crate::{Engine, Error};
pub(super) use class_keys::{
    check_identity_key, first_string_entry, get_or_insert, identity_entry, put_string,
};
pub(in crate::java::bootstrap) use class_keys::{
    copy_into_fresh, key_at, lookup_string, size, string_entries,
};

const MAP: &str = "android/util/ArrayMap";
const EMPTY: &str = "libcore/util/EmptyArray";
const OBJECT: &str = "Ljava/lang/Object;";
const OBJECTS: &str = "[Ljava/lang/Object;";

fn reference(e: &Engine, owner: &str, key: &str, ty: &str) -> Result<u64, Error> {
    match e.java_methods.classes[owner]
        .fields
        .get(&(key.into(), ty.into()))
    {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(Error::InvalidJavaObject(format!("missing {owner}.{key}"))),
    }
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    super::shapes::set_array(e, MAP, "EMPTY_IMMUTABLE_INTS", "[I", 0)?;
    let immutable = create(e, -1)?;
    store(
        e,
        MAP,
        "EMPTY",
        "Landroid/util/ArrayMap;",
        Operand::Reference(immutable),
    )?;
    for name in ["sBaseCacheLock", "sTwiceBaseCacheLock"] {
        let lock = new_default(e, MAP, OBJECT)?;
        store(e, MAP, name, OBJECT, Operand::Reference(lock))?;
    }
    Ok(())
}

pub(in crate::java) fn create(e: &mut Engine, capacity: i32) -> Result<u64, Error> {
    construct(e, &[MAP], |e, id, _| initialize_storage(e, id, capacity))
}

pub(in crate::java) fn initialize_storage(
    e: &mut Engine,
    id: u64,
    capacity: i32,
) -> Result<(), Error> {
    assign(e, id, MAP, "mIdentityHashCode", "Z", Value::Boolean(false))?;
    let (hashes, objects) = if capacity <= 0 {
        classes::initialize_engine(e, EMPTY, e.current_tid)?;
        let hashes = if capacity < 0 {
            reference(e, MAP, "EMPTY_IMMUTABLE_INTS", "[I")?
        } else {
            reference(e, EMPTY, "INT", "[I")?
        };
        (hashes, reference(e, EMPTY, "OBJECT", OBJECTS)?)
    } else {
        allocate_storage(e, capacity)?
    };
    assign(e, id, MAP, "mHashes", "[I", Value::Reference(hashes))?;
    assign(e, id, MAP, "mArray", OBJECTS, Value::Reference(objects))?;
    assign(e, id, MAP, "mSize", "I", Value::Int(0))
}

fn allocate_storage(e: &mut Engine, capacity: i32) -> Result<(u64, u64), Error> {
    if let Some(storage) = cache::take(e, capacity)? {
        return Ok(storage);
    }
    let length = capacity
        .checked_mul(2)
        .ok_or_else(|| Error::Allocation("ArrayMap capacity overflow".into()))?;
    Ok((
        arrays::allocate(e, MAP, "[I", capacity)?,
        arrays::allocate(e, MAP, OBJECTS, length)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    const PACKAGE: &str = "android/app/LoadedApk";
    const TYPE: &str = "Landroid/util/ArrayMap;";

    fn backing(e: &Engine, id: u64) -> (u64, u64) {
        let fields = &e.java_instances.values[&id].fields;
        let field = |name: &str, ty: &str| fields[&(MAP.into(), name.into(), ty.into())].clone();
        assert_eq!(field("mSize", "I"), Value::Int(0));
        assert_eq!(field("mIdentityHashCode", "Z"), Value::Boolean(false));
        let (Value::Reference(h), Value::Reference(a)) =
            (field("mHashes", "[I"), field("mArray", OBJECTS))
        else {
            panic!()
        };
        (h, a)
    }

    #[test]
    fn application_cache_is_allocated_once_for_each_configured_vm() {
        for flag in [true, false] {
            let mut e = Engine::new().unwrap();
            crate::jni::start_main(&mut e).unwrap();
            e.configure_debug_store_enabled(flag).unwrap();
            assert!(e.configure_debug_store_enabled(!flag).is_err());
            classes::initialize_engine(&mut e, PACKAGE, 1).unwrap();
            assert_eq!(
                e.java_methods.classes[PACKAGE].fields[&("DEBUG_STORE_ENABLED".into(), "Z".into())],
                Value::Boolean(flag)
            );
            let map = reference(&e, PACKAGE, "sApplications", TYPE).unwrap();
            let (h, a) = backing(&e, map);
            assert_eq!(arrays::length(&e, h).unwrap(), 4);
            assert_eq!(arrays::length(&e, a).unwrap(), 8);
            assert_ne!(map, reference(&e, MAP, "EMPTY", TYPE).unwrap());
            classes::initialize_engine(&mut e, PACKAGE, 1).unwrap();
            assert_eq!(reference(&e, PACKAGE, "sApplications", TYPE).unwrap(), map);
            assert!(e.configure_debug_store_enabled(!flag).is_err());
        }
    }

    #[test]
    fn cached_capacity_requires_an_attached_thread_before_publication() {
        let mut e = Engine::new().unwrap();
        e.configure_debug_store_enabled(true).unwrap();
        assert!(matches!(
            classes::initialize_engine(&mut e, PACKAGE, 1),
            Err(Error::JniContext(_))
        ));
        assert_eq!(
            e.java_methods.classes[PACKAGE].fields[&("sApplications".into(), TYPE.into())],
            Value::Reference(0)
        );
    }

    #[test]
    fn no_arg_constructor_initializes_the_allocated_receiver_once() {
        use crate::java::{
            constructors,
            instances::{self, Construction},
        };
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let id = instances::allocate(&mut e, MAP, TYPE).unwrap();
        let ctor = droidvm_apk::dex::MemberReference {
            owner: TYPE.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        assert!(constructors::invoke(&mut e, &ctor, id).unwrap());
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains(MAP));
        let (hashes, objects) = backing(&e, id);
        assert_eq!(hashes, reference(&e, EMPTY, "INT", "[I").unwrap());
        assert_eq!(objects, reference(&e, EMPTY, "OBJECT", OBJECTS).unwrap());
        assert_ne!(
            hashes,
            reference(&e, MAP, "EMPTY_IMMUTABLE_INTS", "[I").unwrap()
        );
        assert!(constructors::invoke(&mut e, &ctor, id).is_err());
    }

    #[test]
    fn mutable_empty_map_shares_only_the_object_array_with_the_sentinel() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let normal = create(&mut e, 0).unwrap();
        let immutable = reference(&e, MAP, "EMPTY", TYPE).unwrap();
        let (h, a) = backing(&e, normal);
        let (sentinel, empty) = backing(&e, immutable);
        assert_ne!(h, sentinel);
        assert_eq!(a, empty);
        assert_eq!(
            sentinel,
            reference(&e, MAP, "EMPTY_IMMUTABLE_INTS", "[I").unwrap()
        );
        assert_eq!(h, reference(&e, EMPTY, "INT", "[I").unwrap());
        assert_eq!(a, reference(&e, EMPTY, "OBJECT", OBJECTS).unwrap());
        let lock = reference(&e, MAP, "sBaseCacheLock", OBJECT).unwrap();
        assert_ne!(
            lock,
            reference(&e, MAP, "sTwiceBaseCacheLock", OBJECT).unwrap()
        );
        e.java_methods
            .classes
            .get_mut(MAP)
            .unwrap()
            .fields
            .insert(("mBaseCache".into(), OBJECTS.into()), Value::Reference(a));
        assert!(matches!(
            create(&mut e, 4),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(monitor::unlocked(&e, lock).unwrap());
        let eight = create(&mut e, 8).unwrap();
        assert_eq!(arrays::length(&e, backing(&e, eight).1).unwrap(), 16);
    }
    #[test]
    fn identity_entries_survive_growth_and_recycled_arrays_are_cleared() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let id = create(&mut e, 4).unwrap();
        let four = backing(&e, id);
        let mut keys = vec![];
        for i in 0..13 {
            let key = new_default(&mut e, MAP, OBJECT).unwrap();
            check_identity_key(&e, key).unwrap();
            let result = identity_entry(&mut e, id, key, MAP, |e| create(e, 0)).unwrap();
            keys.push((key, result));
            assert_eq!(size(&e, id).unwrap(), i + 1);
        }
        let fields = &e.java_instances.values[&id].fields;
        let Value::Reference(hash) = fields[&(MAP.into(), "mHashes".into(), "[I".into())] else {
            panic!()
        };
        assert_eq!(arrays::length(&e, hash).unwrap(), 18);
        for (key, result) in keys {
            assert_eq!(
                identity_entry(&mut e, id, key, MAP, |_| panic!()).unwrap(),
                result
            );
        }
        for (capacity, name) in [(4, "mBaseCache"), (8, "mTwiceBaseCache")] {
            let head = reference(&e, MAP, name, OBJECTS).unwrap();
            let hashes = arrays::get_reference(&e, head, 1).unwrap();
            if capacity == 4 {
                assert_eq!((hashes, head), four);
            }
            let fresh = create(&mut e, capacity).unwrap();
            assert_eq!(backing(&e, fresh), (hashes, head));
            for i in 0..capacity * 2 {
                assert_eq!(arrays::get_reference(&e, head, i).unwrap(), 0);
            }
        }
    }

    #[test]
    fn cache_keeps_ten_pairs_and_reuses_them_in_reverse_order() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let maps: [_; 11] = std::array::from_fn(|_| create(&mut e, 4).unwrap());
        let pairs = maps.map(|id| backing(&e, id));
        let keys = ["a", "b", "c", "d", "e"].map(|s| e.new_string(s).unwrap());
        for id in maps {
            for key in keys {
                put_string(&mut e, id, key, id).unwrap();
            }
        }
        assert_eq!(
            e.java_methods.classes[MAP].fields[&("mBaseCacheSize".into(), "I".into())],
            Value::Int(10)
        );
        for &pair in pairs[..10].iter().rev() {
            let fresh = create(&mut e, 4).unwrap();
            assert_eq!(backing(&e, fresh), pair);
        }
        assert_eq!(
            e.java_methods.classes[MAP].fields[&("mBaseCacheSize".into(), "I".into())],
            Value::Int(0)
        );
        let fresh = create(&mut e, 4).unwrap();
        assert!(!pairs.contains(&backing(&e, fresh)));
    }
}
