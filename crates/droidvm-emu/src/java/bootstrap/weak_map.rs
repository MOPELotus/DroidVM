//! Android 16 WeakHashMap.java:289–323,459–480,712–727. For non-null identity keys
//! only, before the first collection or resize. Caller holds the owner lock.
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};
const WEAK_MAP: &str = "java/util/WeakHashMap";
const ENTRY: &str = "java/util/WeakHashMap$Entry";
const NEXT: &str = "Ljava/util/WeakHashMap$Entry;";
pub(super) const REF: &str = "java/lang/ref/Reference";
pub(super) const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";

pub(super) fn invalid() -> Error {
    Error::InvalidJavaObject("invalid initial weak map".into())
}

pub(super) fn get(e: &Engine, id: u64, key: &str, ty: &str) -> Result<Value, Error> {
    let obj = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    obj.fields
        .get(&(obj.class.clone(), key.into(), ty.into()))
        .cloned()
        .ok_or_else(invalid)
}

pub(super) fn insert_fresh(e: &mut Engine, map: u64, id: u64, value: u64) -> Result<(), Error> {
    put_identity(e, map, id, value).map(|_| ())
}

fn referent(e: &Engine, entry: u64) -> Result<u64, Error> {
    let obj = e.java_instances.values.get(&entry).ok_or_else(invalid)?;
    match obj
        .fields
        .get(&(REF.into(), "referent".into(), "Ljava/lang/Object;".into()))
    {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(invalid()),
    }
}

fn put_identity(e: &mut Engine, map: u64, id: u64, value: u64) -> Result<u64, Error> {
    if id == 0 {
        return Err(invalid());
    }
    let (
        Value::Reference(table),
        Value::Reference(queue),
        Value::Int(size),
        Value::Int(threshold),
        Value::Int(mods),
    ) = (
        get(e, map, "table", "[Ljava/util/WeakHashMap$Entry;")?,
        get(e, map, "queue", QUEUE)?,
        get(e, map, "size", "I")?,
        get(e, map, "threshold", "I")?,
        get(e, map, "modCount", "I")?,
    )
    else {
        return Err(invalid());
    };
    if arrays::length(e, table)? != 16
        || threshold != 12
        || size != mods
        || size < 0
        || get(e, queue, "head", "Ljava/lang/ref/Reference;")? != Value::Reference(0)
    {
        return Err(invalid());
    }
    let mut h = e.managed_identity_hash(id)?;
    h ^= (h >> 20) ^ (h >> 12);
    h ^= (h >> 7) ^ (h >> 4);
    let bucket = (h & 15) as i32;
    let next = arrays::get_reference(e, table, bucket)?;
    let mut node = next;
    let mut remaining = size;
    while node != 0 {
        if remaining == 0 {
            return Err(invalid());
        }
        remaining -= 1;
        if get(e, node, "hash", "I")? == Value::Int(h as i32) && referent(e, node)? == id {
            let Value::Reference(old) = get(e, node, "value", "Ljava/lang/Object;")? else {
                return Err(invalid());
            };
            if old != value {
                assign(
                    e,
                    node,
                    ENTRY,
                    "value",
                    "Ljava/lang/Object;",
                    Value::Reference(value),
                )?;
            }
            return Ok(old);
        }
        let Value::Reference(link) = get(e, node, "next", NEXT)? else {
            return Err(invalid());
        };
        node = link;
    }
    if size >= threshold {
        return Err(Error::JavaLinkingUnavailable(
            "initial WeakHashMap resize".into(),
        ));
    }
    let entry = new_entry(e, id, value, queue, h, next)?;
    arrays::put_reference(e, table, bucket, entry)?;
    assign(e, map, WEAK_MAP, "modCount", "I", Value::Int(mods + 1))?;
    assign(e, map, WEAK_MAP, "size", "I", Value::Int(size + 1))?;
    Ok(0)
}

fn new_entry(
    e: &mut Engine,
    id: u64,
    value: u64,
    queue: u64,
    h: u32,
    next: u64,
) -> Result<u64, Error> {
    construct(
        e,
        &[REF, "java/lang/ref/WeakReference", ENTRY],
        |e, obj, owner| {
            match owner {
                REF => {
                    assign(
                        e,
                        obj,
                        REF,
                        "referent",
                        "Ljava/lang/Object;",
                        Value::Reference(id),
                    )?;
                    assign(e, obj, REF, "queue", QUEUE, Value::Reference(queue))?;
                }
                ENTRY => {
                    assign(
                        e,
                        obj,
                        ENTRY,
                        "value",
                        "Ljava/lang/Object;",
                        Value::Reference(value),
                    )?;
                    assign(e, obj, ENTRY, "hash", "I", Value::Int(h as i32))?;
                    assign(e, obj, ENTRY, "next", NEXT, Value::Reference(next))?;
                }
                _ => {}
            }
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::super::new_default;
    use super::*;
    #[test]
    fn same_identity_replaces_even_at_threshold_without_relinking() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let map = new_default(&mut e, WEAK_MAP, "Ljava/util/WeakHashMap;").unwrap();
        let mut keys = Vec::new();
        for _ in 0..12 {
            e.java_methods.next_hash = Some(7);
            let key = new_default(&mut e, WEAK_MAP, "Ljava/lang/Object;").unwrap();
            keys.push(key);
            insert_fresh(&mut e, map, key, 0).unwrap();
        }
        let Value::Reference(table) =
            get(&e, map, "table", "[Ljava/util/WeakHashMap$Entry;").unwrap()
        else {
            panic!()
        };
        let head = arrays::get_reference(&e, table, 7).unwrap();
        assert_eq!(put_identity(&mut e, map, keys[0], keys[1]).unwrap(), 0);
        assert_eq!(put_identity(&mut e, map, keys[0], 0).unwrap(), keys[1]);
        assert_eq!(put_identity(&mut e, map, keys[11], 0).unwrap(), 0);
        assert_eq!(arrays::get_reference(&e, table, 7).unwrap(), head);
        assert_eq!(get(&e, map, "size", "I").unwrap(), Value::Int(12));
        assert_eq!(get(&e, map, "modCount", "I").unwrap(), Value::Int(12));
    }
}
