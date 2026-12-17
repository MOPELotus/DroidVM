//! Android 16 WeakHashMap.java:289–323,459–480,600–624,712–727. For non-null identity keys
//! only, before the first collection. Caller holds the owner lock.
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};
const WEAK_MAP: &str = "java/util/WeakHashMap";
const ENTRY: &str = "java/util/WeakHashMap$Entry";
const TABLE: &str = "[Ljava/util/WeakHashMap$Entry;";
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

// Android 16 WeakHashMap.java:769–825. The owner holds the lock,
// keys remain strongly reachable, and the reference queue must be empty.
pub(super) fn for_each_key(
    e: &mut Engine,
    map: u64,
    mut visit: impl FnMut(&mut Engine, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    let (Value::Reference(table), Value::Reference(queue), Value::Int(mut left)) = (
        get(e, map, "table", TABLE)?,
        get(e, map, "queue", QUEUE)?,
        get(e, map, "size", "I")?,
    ) else {
        return Err(invalid());
    };
    if get(e, queue, "head", "Ljava/lang/ref/Reference;")? != Value::Reference(0) {
        return Err(invalid());
    }
    if left == 0 {
        return Ok(());
    }
    for i in (0..arrays::length(e, table)?).rev() {
        let mut entry = arrays::get_reference(e, table, i as i32)?;
        while entry != 0 {
            if left <= 0 {
                return Err(invalid());
            }
            left -= 1;
            visit(e, referent(e, entry)?)?;
            let Value::Reference(next) = get(e, entry, "next", NEXT)? else {
                return Err(invalid());
            };
            entry = next;
        }
    }
    if left != 0 {
        return Err(invalid());
    }
    Ok(())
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

pub(super) fn put_identity(e: &mut Engine, map: u64, id: u64, value: u64) -> Result<u64, Error> {
    mutate(e, map, id, Some(value))
}

pub(super) fn remove_identity(e: &mut Engine, map: u64, id: u64) -> Result<u64, Error> {
    mutate(e, map, id, None)
}

fn identity_hash(e: &mut Engine, id: u64) -> Result<u32, Error> {
    if id == 0 {
        return Err(invalid());
    }
    let mut h = e.managed_identity_hash(id)?;
    h ^= (h >> 20) ^ (h >> 12);
    Ok(h ^ (h >> 7) ^ (h >> 4))
}
fn mutate(e: &mut Engine, map: u64, id: u64, value: Option<u64>) -> Result<u64, Error> {
    let (
        Value::Reference(table),
        Value::Reference(queue),
        Value::Int(size),
        Value::Int(threshold),
        Value::Int(mods),
    ) = (
        get(e, map, "table", TABLE)?,
        get(e, map, "queue", QUEUE)?,
        get(e, map, "size", "I")?,
        get(e, map, "threshold", "I")?,
        get(e, map, "modCount", "I")?,
    )
    else {
        return Err(invalid());
    };
    let capacity = arrays::length(e, table)?;
    if !(16..=1 << 30).contains(&capacity)
        || !capacity.is_power_of_two()
        || get(e, map, "loadFactor", "F")? != Value::FloatBits(0.75_f32.to_bits())
        || !(threshold == (capacity - capacity / 4) as i32
            || (capacity == 1 << 30 && threshold == i32::MAX))
        || size > threshold
        || size == i32::MAX
        || size < 0
        || get(e, queue, "head", "Ljava/lang/ref/Reference;")? != Value::Reference(0)
    {
        return Err(invalid());
    }
    let h = identity_hash(e, id)?;
    let bucket = (h & (capacity as u32 - 1)) as i32;
    let next = arrays::get_reference(e, table, bucket)?;
    let mut previous = 0;
    let mut node = next;
    let mut remaining = size;
    while node != 0 {
        if remaining == 0 {
            return Err(invalid());
        }
        remaining -= 1;
        let Value::Reference(link) = get(e, node, "next", NEXT)? else {
            return Err(invalid());
        };
        if get(e, node, "hash", "I")? == Value::Int(h as i32) && referent(e, node)? == id {
            let Value::Reference(old) = get(e, node, "value", "Ljava/lang/Object;")? else {
                return Err(invalid());
            };
            let Some(value) = value else {
                assign(
                    e,
                    map,
                    WEAK_MAP,
                    "modCount",
                    "I",
                    Value::Int(mods.wrapping_add(1)),
                )?;
                assign(e, map, WEAK_MAP, "size", "I", Value::Int(size - 1))?;
                if previous == 0 {
                    arrays::put_reference(e, table, bucket, link)?;
                } else {
                    assign(e, previous, ENTRY, "next", NEXT, Value::Reference(link))?;
                }
                return Ok(old);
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
        previous = node;
        node = link;
    }
    let Some(value) = value else {
        return Ok(0);
    };
    let entry = new_entry(e, id, value, queue, h, next)?;
    arrays::put_reference(e, table, bucket, entry)?;
    assign(
        e,
        map,
        WEAK_MAP,
        "modCount",
        "I",
        Value::Int(mods.wrapping_add(1)),
    )?;
    assign(e, map, WEAK_MAP, "size", "I", Value::Int(size + 1))?;
    if size + 1 > threshold {
        resize(e, map, table, capacity as i32, size + 1)?;
    }
    Ok(0)
}

// WeakHashMap.java:193–195,477–478,496–541. With no cleared references,
// transfer keeps every entry, so the shrink-back branch is unreachable.
fn resize(
    e: &mut Engine,
    map: u64,
    table: u64,
    capacity: i32,
    mut remaining: i32,
) -> Result<(), Error> {
    if capacity == 1 << 30 {
        return assign(e, map, WEAK_MAP, "threshold", "I", Value::Int(i32::MAX));
    }
    let n = capacity * 2;
    let dest = arrays::allocate(e, WEAK_MAP, TABLE, n)?;
    for i in 0..capacity {
        let mut entry = arrays::get_reference(e, table, i)?;
        arrays::put_reference(e, table, i, 0)?;
        while entry != 0 {
            if remaining == 0 {
                return Err(invalid());
            }
            remaining -= 1;
            referent(e, entry)?;
            let (Value::Int(h), Value::Reference(next)) =
                (get(e, entry, "hash", "I")?, get(e, entry, "next", NEXT)?)
            else {
                return Err(invalid());
            };
            let bucket = h & (n - 1);
            let head = arrays::get_reference(e, dest, bucket)?;
            assign(e, entry, ENTRY, "next", NEXT, Value::Reference(head))?;
            arrays::put_reference(e, dest, bucket, entry)?;
            entry = next;
        }
    }
    if remaining != 0 {
        return Err(invalid());
    }
    assign(e, map, WEAK_MAP, "table", TABLE, Value::Reference(dest))?;
    assign(e, map, WEAK_MAP, "threshold", "I", Value::Int(n - n / 4))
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
    #[test]
    fn unlink_preserves_collisions_and_allows_reinsertion() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let map = new_default(&mut e, WEAK_MAP, "Ljava/util/WeakHashMap;").unwrap();
        let [a, b, c] = [0; 3].map(|_| {
            e.java_methods.next_hash = Some(7);
            let key = new_default(&mut e, WEAK_MAP, "Ljava/lang/Object;").unwrap();
            insert_fresh(&mut e, map, key, key).unwrap();
            key
        });
        assert_eq!(remove_identity(&mut e, map, b).unwrap(), b);
        assert_eq!(remove_identity(&mut e, map, b).unwrap(), 0);
        assert_eq!(remove_identity(&mut e, map, c).unwrap(), c);
        insert_fresh(&mut e, map, b, 0).unwrap();
        assert_eq!(remove_identity(&mut e, map, a).unwrap(), a);
        assert_eq!(remove_identity(&mut e, map, b).unwrap(), 0);
        assert_eq!(get(&e, map, "size", "I").unwrap(), Value::Int(0));
        assert_eq!(get(&e, map, "modCount", "I").unwrap(), Value::Int(8));
    }
    #[test]
    fn two_transfers_preserve_values_across_split_buckets() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let map = new_default(&mut e, WEAK_MAP, "Ljava/util/WeakHashMap;").unwrap();
        let mut keys = Vec::new();
        for seed in 1..=25 {
            e.java_methods.next_hash = Some(seed * 16);
            let key = new_default(&mut e, WEAK_MAP, "Ljava/lang/Object;").unwrap();
            keys.push(key);
            assert_eq!(put_identity(&mut e, map, key, key).unwrap(), 0);
        }
        let Value::Reference(table) = get(&e, map, "table", TABLE).unwrap() else {
            panic!()
        };
        assert_eq!(arrays::length(&e, table).unwrap(), 64);
        assert_eq!(get(&e, map, "threshold", "I").unwrap(), Value::Int(48));
        for key in keys {
            assert_eq!(put_identity(&mut e, map, key, 0).unwrap(), key);
        }
        assert_eq!(get(&e, map, "size", "I").unwrap(), Value::Int(25));
        assert_eq!(get(&e, map, "modCount", "I").unwrap(), Value::Int(25));
    }
}
