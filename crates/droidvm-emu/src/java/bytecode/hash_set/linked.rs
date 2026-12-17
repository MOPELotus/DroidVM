//! Android 16 LinkedHashSet.java:158–183 and HashSet.java:170–171,227–229,244–246.
use super::{INTERFACE, SET};
use crate::java::{
    bootstrap::{self, charset::table::mutation},
    bytecode::{Register, Returned},
    classes,
    constructors::{assign, throwable},
    linking::{self, Dispatch},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) const CLASS: &str = "java/util/LinkedHashSet";
const MAP: &str = "java/util/HashMap";
const COLLECTION: &str = "java/util/Collection";
const MAP_TYPE: &str = "Ljava/util/HashMap;";

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Int(cap)) = argument else {
        return Err(Error::InvalidJavaMethod(
            "missing LinkedHashSet capacity".into(),
        ));
    };
    if cap < 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(
                e,
                &format!("Illegal initial capacity: {cap}"),
            )?,
        });
    }
    // HashMap.java:444–454. The first put allocates tableSizeFor(cap).
    let map = bootstrap::new_default(e, SET, "Ljava/util/LinkedHashMap;")?;
    let initial = (cap.min(1 << 30) as u32).next_power_of_two() as i32;
    assign(e, map, MAP, "threshold", "I", Value::Int(initial))?;
    assign(e, id, SET, "map", MAP_TYPE, Value::Reference(map))
}

pub(super) fn backing(e: &Engine, id: u64) -> Result<u64, Error> {
    match e.java_instances.values[&id]
        .fields
        .get(&(SET.into(), "map".into(), MAP_TYPE.into()))
    {
        Some(Value::Reference(map))
            if e.java_instances
                .values
                .get(map)
                .is_some_and(|v| v.class == "java/util/LinkedHashMap") =>
        {
            Ok(*map)
        }
        _ => Err(Error::InvalidJavaObject(
            "missing LinkedHashSet backing map".into(),
        )),
    }
}
// Android 16 LinkedHashSet.java:180–183. Only exact modeled collections
// are snapshotted. None of their size/iterator methods can call guest code.
pub(in crate::java) fn source(
    e: &mut Engine,
    id: u64,
    argument: Option<&Value>,
) -> Result<Vec<u64>, Error> {
    if e.java_instances.values[&id].class != CLASS {
        return Err(Error::JavaLinkingUnavailable(
            "LinkedHashSet subclass addAll".into(),
        ));
    }
    match argument {
        Some(Value::Reference(0)) => Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        }),
        Some(Value::Reference(collection)) => super::order_of_collection(e, *collection),
        _ => Err(Error::InvalidJavaMethod(
            "expected source collection".into(),
        )),
    }
}

// HashMap.calculateHashMapCapacity rounds size / 0.75 up before
// HashMap.tableSizeFor selects the next power of two.
pub(in crate::java) fn capacity(len: usize) -> i32 {
    let n = len.clamp(12, 1 << 30) as u64;
    (n * 4).div_ceil(3) as i32
}

pub(in crate::java) fn populate(e: &mut Engine, id: u64, values: Vec<u64>) -> Result<(), Error> {
    let map = backing(e, id)?;
    let value = present(e)?;
    for key in values {
        mutation::access(e, map, key, Some(value))?;
    }
    Ok(())
}

fn present(e: &Engine) -> Result<u64, Error> {
    match e.java_methods.classes[SET]
        .fields
        .get(&("PRESENT".into(), "Ljava/lang/Object;".into()))
    {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(Error::InvalidJavaField("missing HashSet.PRESENT".into())),
    }
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    interface: bool,
) -> Result<Option<Returned>, Error> {
    let owner = classes::name(&target.owner)?;
    if !matches!(owner.as_str(), CLASS | SET | COLLECTION | INTERFACE)
        || !super::declared(e, SET, &target.name, &target.descriptor)?
    {
        return Ok(None);
    }
    let mode = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (declaring, _) = linking::virtual_method(e, caller, target, id, mode)?;
    if declaring != SET {
        return Ok(None);
    }
    let map = backing(e, id)?;
    let word = match (target.name.as_str(), args) {
        ("size", []) => mutation::integer(e, map, MAP, "size")? as u32,
        ("isEmpty", []) => u32::from(mutation::integer(e, map, MAP, "size")? == 0),
        (method @ ("add" | "contains" | "remove"), [arg]) => {
            let key = match arg {
                Register::Reference(key) => *key,
                Register::Word(0) => 0,
                _ => {
                    return Err(Error::InvalidJavaMethod(
                        "expected set element reference".into(),
                    ))
                }
            };
            u32::from(match method {
                "add" => {
                    let value = present(e)?;
                    mutation::access(e, map, key, Some(value))? == 0
                }
                "remove" => {
                    let value = present(e)?;
                    mutation::remove(e, map, key)? == value
                }
                _ => mutation::access(e, map, key, None)? != 0,
            })
        }
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "LinkedHashSet.{}{}",
                target.name, target.descriptor
            )))
        }
    };
    Ok(Some(Returned::Word(word)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors, instances};

    fn target(owner: &str, name: &str, descriptor: &str) -> MemberReference {
        MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn new(e: &mut Engine, cap: i32) -> Result<u64, Error> {
        let id = instances::allocate(e, SET, "Ljava/util/LinkedHashSet;")?;
        assert!(constructors::invoke_with_int(
            e,
            &target(CLASS, "<init>", "(I)V"),
            id,
            cap
        )?);
        Ok(id)
    }

    fn call(e: &mut Engine, id: u64, owner: &str, name: &str, key: Option<u64>) -> u32 {
        let desc = match name {
            "size" => "()I",
            "isEmpty" => "()Z",
            _ => "(Ljava/lang/Object;)Z",
        };
        let args = key.map(|k| {
            if k == 0 {
                Register::Word(0)
            } else {
                Register::Reference(k)
            }
        });
        let Some(Returned::Word(result)) = super::super::invoke_call(
            e,
            SET,
            &target(owner, name, desc),
            id,
            args.as_slice(),
            matches!(owner, COLLECTION | INTERFACE),
        )
        .unwrap() else {
            panic!()
        };
        result
    }

    fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
        let Value::Reference(value) =
            e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    }

    #[test]
    fn linked_hash_set_grows_without_reordering_or_replacing_equal_keys() {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e, 0).unwrap();
        let map = backing(&e, id).unwrap();
        assert_eq!(mutation::integer(&e, map, MAP, "threshold").unwrap(), 1);
        assert_eq!(call(&mut e, id, CLASS, "isEmpty", None), 1);
        let a = e.new_string("Aa").unwrap();
        let b = e.new_string("BB").unwrap();
        let copy = e.new_string("Aa").unwrap();
        assert_ne!(a, copy);
        let mut order = vec![a, b, 0];
        for i in 0..30 {
            order.push(e.new_string(&format!("k{i}")).unwrap());
        }
        for key in &order {
            assert_eq!(call(&mut e, id, COLLECTION, "add", Some(*key)), 1);
        }
        assert_eq!(call(&mut e, id, INTERFACE, "add", Some(copy)), 0);
        assert_eq!(call(&mut e, id, CLASS, "add", Some(0)), 0);
        assert_eq!(call(&mut e, id, SET, "size", None), 33);
        assert_eq!(call(&mut e, id, COLLECTION, "contains", Some(copy)), 1);
        assert_eq!(mutation::integer(&e, map, MAP, "modCount").unwrap(), 33);
        let link = "Ljava/util/LinkedHashMap$Entry;";
        let owner = "java/util/LinkedHashMap";
        let entry = "java/util/LinkedHashMap$Entry";
        let mut node = reference(&e, map, owner, "head", link);
        let mut prev = 0;
        for key in order {
            assert_eq!(call(&mut e, id, INTERFACE, "contains", Some(key)), 1);
            assert_eq!(reference(&e, node, entry, "before", link), prev);
            assert_eq!(
                reference(
                    &e,
                    node,
                    "java/util/HashMap$Node",
                    "key",
                    "Ljava/lang/Object;"
                ),
                key
            );
            prev = node;
            node = reference(&e, node, entry, "after", link);
        }
        assert_eq!(node, 0);
        assert_eq!(reference(&e, map, owner, "tail", link), prev);
    }

    #[test]
    fn capacity_is_lazy_and_negative_capacity_throws() {
        let mut e = Engine::new().unwrap();
        let default = bootstrap::new_default(&mut e, SET, "Ljava/util/LinkedHashSet;").unwrap();
        for (id, expected) in [
            (default, 16),
            (new(&mut e, 39).unwrap(), 64),
            (new(&mut e, i32::MAX).unwrap(), 1 << 30),
        ] {
            let map = backing(&e, id).unwrap();
            assert_eq!(
                mutation::integer(&e, map, MAP, "threshold").unwrap(),
                expected
            );
            assert_eq!(
                reference(&e, map, MAP, "table", "[Ljava/util/HashMap$Node;"),
                0
            );
        }
        let Err(Error::UncaughtJavaException { object }) = new(&mut e, -1) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
    }
}

#[cfg(test)]
mod collection_tests;
