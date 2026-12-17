//! Android 16 Properties.java:142–211 and Hashtable.java:235–241.
use super::{class_value::store, unsafe_singleton};
use crate::java::{
    constructors,
    fields::{self, Operand},
    instances,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
use std::sync::atomic::{fence, Ordering};

pub(in crate::java) const OWNER: &str = "java/util/Properties";
const PROP: &str = "Ljava/util/Properties;";
const UNSAFE: &str = "Ljdk/internal/misc/Unsafe;";
const TABLE: &str = "Ljava/util/concurrent/ConcurrentHashMap;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let object = unsafe_singleton::get(e, OWNER)?;
    store(e, OWNER, "UNSAFE", UNSAFE, Operand::Reference(object))
}

fn member(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: PROP.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

pub(in crate::java) fn construct(
    e: &mut Engine,
    id: u64,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let (defaults, capacity) = match arg {
        None => (0, 8),
        Some(Value::Int(n)) => (0, *n),
        Some(Value::Reference(parent)) => (*parent, 8),
        _ => {
            return Err(Error::InvalidJavaObject(
                "invalid Properties constructor argument".into(),
            ))
        }
    };
    let map = instances::allocate(e, OWNER, TABLE)?;
    let target = MemberReference {
        owner: TABLE.into(),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    if !constructors::invoke_with_int(e, &target, map, capacity)? {
        return Err(Error::InvalidJavaMethod("missing map constructor".into()));
    }
    for (name, ty, value) in [("map", TABLE, map), ("defaults", PROP, defaults)] {
        fields::write_instance(
            e,
            OWNER,
            "<init>",
            &member(name, ty),
            2,
            id,
            Operand::Reference(value),
        )?;
    }
    let unsafe_id = unsafe_singleton::get(e, OWNER)?;
    if fields::read(e, OWNER, &member("UNSAFE", UNSAFE), 2)? != Operand::Reference(unsafe_id) {
        return Err(Error::InvalidJavaObject("invalid Properties.UNSAFE".into()));
    }
    fence(Ordering::Release);
    Ok(())
}

fn reference(e: &mut Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let Operand::Reference(value) = fields::read_instance(e, OWNER, &member(name, ty), 2, id)?
    else {
        return Err(Error::InvalidJavaField(
            "invalid Properties reference".into(),
        ));
    };
    Ok(value)
}
pub(super) fn table(e: &mut Engine, id: u64) -> Result<u64, Error> {
    reference(e, id, "map", TABLE)
}
pub(super) fn get(e: &mut Engine, id: u64, key: &str) -> Result<u64, Error> {
    let key = e.new_string(key)?;
    get_string(e, id, key)
}

pub(in crate::java) fn get_string(e: &mut Engine, mut id: u64, key: u64) -> Result<u64, Error> {
    let mut seen = std::collections::HashSet::new();
    while id != 0 {
        if !seen.insert(id) {
            return Err(Error::JavaLinkingUnavailable(
                "cyclic Properties defaults".into(),
            ));
        }
        let map = table(e, id)?;
        let value = crate::java::map_lookup::get(e, map, key)?;
        if value != 0 && crate::strings::is_string(e, value) {
            return Ok(value);
        }
        id = reference(e, id, "defaults", PROP)?;
    }
    Ok(0)
}

// Properties.java:1313–1331. Only getProperty walks the defaults chain.
pub(in crate::java) fn contains_key(e: &mut Engine, id: u64, key: u64) -> Result<bool, Error> {
    let map = table(e, id)?;
    Ok(crate::java::map_lookup::get(e, map, key)? != 0)
}

#[test]
fn contains_key_uses_local_map_only() {
    use crate::java::{
        bootstrap::{concurrent_map::tests::fixture, new_default},
        map_lookup::startup::change,
    };
    let mut e = fixture();
    let parent = new_default(&mut e, OWNER, PROP).unwrap();
    let id = instances::allocate(&mut e, OWNER, PROP).unwrap();
    let ctor = member("<init>", "(Ljava/util/Properties;)V");
    assert!(
        constructors::invoke_argument(&mut e, &ctor, id, Some(Value::Reference(parent))).unwrap()
    );
    let key = e.new_string("name").unwrap();
    let other = e.new_string("name").unwrap();
    let value = e.new_string("value").unwrap();
    assert!(!contains_key(&mut e, id, key).unwrap());
    let defaults = table(&mut e, parent).unwrap();
    change(&mut e, defaults, key, Some(value)).unwrap();
    assert_eq!(get_string(&mut e, id, other).unwrap(), value);
    assert!(!contains_key(&mut e, id, other).unwrap());
    let local = table(&mut e, id).unwrap();
    change(&mut e, local, key, Some(value)).unwrap();
    assert!(contains_key(&mut e, id, other).unwrap());
    change(&mut e, local, key, None).unwrap();
    assert!(!contains_key(&mut e, id, other).unwrap());
    assert!(matches!(
        contains_key(&mut e, id, 0),
        Err(Error::UncaughtJavaException { .. })
    ));
}
