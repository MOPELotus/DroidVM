//! WeakHashMap.java:308–323,459–480. For newly constructed identity keys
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
    if size >= threshold {
        return Err(Error::JavaLinkingUnavailable(
            "initial WeakHashMap resize".into(),
        ));
    }
    let mut h = e.managed_identity_hash(id)?;
    h ^= (h >> 20) ^ (h >> 12);
    h ^= (h >> 7) ^ (h >> 4);
    let bucket = (h & 15) as i32;
    let next = arrays::get_reference(e, table, bucket)?;
    let entry = construct(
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
    )?;
    arrays::put_reference(e, table, bucket, entry)?;
    assign(e, map, WEAK_MAP, "modCount", "I", Value::Int(mods + 1))?;
    assign(e, map, WEAK_MAP, "size", "I", Value::Int(size + 1))
}
