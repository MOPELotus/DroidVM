//! Android 16 HashMap.java:335,454,630–755. The two bootstrap maps start
//! with either `HashMap()` or the backing `HashMap(5)` of `Charset.aliases()`.
pub(in crate::java) mod mutation;
use crate::java::{
    arrays, assignability, constructors,
    instances::{Construction, Instance},
    values::Value,
};
use crate::{strings, Engine, Error};

const MAP: &str = "java/util/HashMap";
const TABLE: &str = "[Ljava/util/HashMap$Node;";
const NODE: &str = "java/util/HashMap$Node";
const LINK: &str = "Ljava/util/HashMap$Node;";
const OBJECT: &str = "Ljava/lang/Object;";
const LIMIT: usize = 8;

fn invalid(message: &str) -> Error {
    Error::InvalidJavaObject(message.into())
}

fn complete<'a>(e: &'a Engine, id: u64, class: &str) -> Result<&'a Instance, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|i| i.class == class && i.construction == Construction::Complete)
        .ok_or_else(|| invalid("unexpected HashMap instance or node"))
}

fn field(object: &Instance, name: &str, ty: &str) -> Result<Value, Error> {
    object
        .fields
        .get(&(object.class.clone(), name.into(), ty.into()))
        .cloned()
        .ok_or_else(|| invalid("missing HashMap field"))
}

fn reference(object: &Instance, name: &str, ty: &str) -> Result<u64, Error> {
    match field(object, name, ty)? {
        Value::Reference(id) => Ok(id),
        _ => Err(invalid("invalid HashMap reference field")),
    }
}

fn hash(e: &mut Engine, key: u64) -> Result<u32, Error> {
    let h = strings::hash_code(e, key)?;
    Ok(h ^ (h >> 16))
}

pub(super) fn populate(e: &mut Engine, map: u64, entries: &[(u64, u64)]) -> Result<(), Error> {
    let object = complete(e, map, MAP)?;
    if entries.len() > LIMIT
        || reference(object, "table", TABLE)? != 0
        || field(object, "size", "I")? != Value::Int(0)
        || field(object, "modCount", "I")? != Value::Int(0)
        || field(object, "loadFactor", "F")? != Value::FloatBits(0.75_f32.to_bits())
    {
        return Err(invalid(
            "expected a fresh bootstrap HashMap and at most eight entries",
        ));
    }
    // resize() preserves the relative order of each split chain. For this
    // bounded batch we can allocate the final array directly, even if the
    // seventh insertion would have doubled an eight-slot alias table.
    let capacity = match field(object, "threshold", "I")? {
        Value::Int(8) if entries.len() <= 6 => 8,
        Value::Int(0 | 8) => 16,
        _ => return Err(invalid("unsupported bootstrap HashMap capacity")),
    };
    if entries.is_empty() {
        return Ok(());
    }
    let mut keys = Vec::with_capacity(entries.len());
    for &(key, value) in entries {
        let units = strings::contents(e, key)?;
        if units.is_empty() || keys.contains(&units) {
            return Err(invalid("empty or duplicate bootstrap HashMap key"));
        }
        keys.push(units);
        assignability::reference_descriptor(e, value)?;
    }

    publish(e, map, capacity, entries, hash)
}

// Only for prevalidated, distinct keys in a fresh bootstrap map. Capacity
// is the final power of two after all resizes. Callers supply the spread hash.
pub(in crate::java::bootstrap) fn publish(
    e: &mut Engine,
    map: u64,
    capacity: i32,
    entries: &[(u64, u64)],
    spread_hash: fn(&mut Engine, u64) -> Result<u32, Error>,
) -> Result<(), Error> {
    // Prepending in reverse order yields the same next links as putVal's
    // tail insertion. The map stays empty until every node is constructed.
    let table = arrays::allocate(e, MAP, TABLE, capacity)?;
    for &(key, value) in entries.iter().rev() {
        let spread = spread_hash(e, key)? as i32;
        let bucket = spread & (capacity - 1);
        let next = arrays::get_reference(e, table, bucket)?;
        let node = constructors::charset::node(e, spread, key, value, next)?;
        arrays::put_reference(e, table, bucket, node)?;
    }
    let fields = &mut e.java_instances.values.get_mut(&map).unwrap().fields;
    let size = Value::Int(entries.len() as i32);
    for (name, ty, value) in [
        ("table", TABLE, Value::Reference(table)),
        ("threshold", "I", Value::Int(capacity * 3 / 4)),
        ("size", "I", size.clone()),
        ("modCount", "I", size),
    ] {
        *fields
            .get_mut(&(MAP.into(), name.into(), ty.into()))
            .unwrap() = value;
    }
    Ok(())
}

pub(super) fn lookup(e: &mut Engine, map: u64, key: u64) -> Result<Option<u64>, Error> {
    let table = reference(complete(e, map, MAP)?, "table", TABLE)?;
    let spread = hash(e, key)? as i32;
    if table == 0 {
        return Ok(None);
    }
    let capacity = arrays::length(e, table)?;
    if arrays::descriptor(e, table) != Some(TABLE) || !matches!(capacity, 8 | 16) {
        return Err(invalid("unexpected bootstrap HashMap table"));
    }
    let mut current = arrays::get_reference(e, table, spread & (capacity as i32 - 1))?;
    let units = strings::contents(e, key)?;
    for _ in 0..LIMIT {
        if current == 0 {
            return Ok(None);
        }
        let node = complete(e, current, NODE)?;
        let Value::Int(stored) = field(node, "hash", "I")? else {
            return Err(invalid("invalid HashMap node hash"));
        };
        if stored == spread {
            let other = reference(node, "key", OBJECT)?;
            if key == other || units == strings::contents(e, other)? {
                let value = reference(node, "value", OBJECT)?;
                assignability::reference_descriptor(e, value)?;
                return Ok(Some(value));
            }
        }
        current = reference(node, "next", LINK)?;
    }
    if current != 0 {
        return Err(invalid("excessive or cyclic bootstrap HashMap chain"));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::class_value::new_default;

    fn empty(e: &mut Engine) -> u64 {
        new_default(e, MAP, "Ljava/util/HashMap;").unwrap()
    }

    fn check_map(e: &Engine, map: u64, size: i32, threshold: i32) -> u64 {
        let m = complete(e, map, MAP).unwrap();
        for (name, expected) in [("size", size), ("modCount", size), ("threshold", threshold)] {
            assert_eq!(field(m, name, "I").unwrap(), Value::Int(expected));
        }
        reference(m, "table", TABLE).unwrap()
    }

    #[test]
    fn lookup_follows_real_buckets_in_insertion_order_and_keeps_the_sign_bit() {
        let mut e = Engine::new().unwrap();
        let map = empty(&mut e);
        let [first, second, equal, absent, negative, left, right] = [
            "AaAa",
            "BBBB",
            "BBBB",
            "AaBB",
            "polygenelubricants",
            "left",
            "right",
        ]
        .map(|s| e.new_string(s).unwrap());
        assert_ne!(second, equal);
        assert_eq!(lookup(&mut e, map, first).unwrap(), None);
        populate(
            &mut e,
            map,
            &[(first, left), (second, right), (negative, map)],
        )
        .unwrap();
        let table = check_map(&e, map, 3, 12);
        assert_eq!(arrays::descriptor(&e, table), Some(TABLE));
        assert_eq!(arrays::length(&e, table).unwrap(), 16);

        // "AaAa", "BBBB" and "AaBB" all have String hashCode 2_031_744.
        let mut id = arrays::get_reference(&e, table, 15).unwrap();
        for (key, value) in [(first, left), (second, right)] {
            let node = complete(&e, id, NODE).unwrap();
            assert_eq!(field(node, "hash", "I").unwrap(), Value::Int(2_031_775));
            assert_eq!(reference(node, "key", OBJECT).unwrap(), key);
            assert_eq!(reference(node, "value", OBJECT).unwrap(), value);
            id = reference(node, "next", LINK).unwrap();
        }
        assert_eq!(id, 0);
        let id = arrays::get_reference(&e, table, 0).unwrap();
        let node = complete(&e, id, NODE).unwrap();
        assert_eq!(
            field(node, "hash", "I").unwrap(),
            Value::Int(i32::MIN + 0x8000)
        );
        for (key, expected) in [
            (first, Some(left)),
            (equal, Some(right)),
            (absent, None),
            (negative, Some(map)),
        ] {
            assert_eq!(lookup(&mut e, map, key).unwrap(), expected);
        }
        assert!(populate(&mut e, map, &[(absent, left)]).is_err());
        assert_eq!(check_map(&e, map, 3, 12), table);
    }

    #[test]
    fn sized_hash_set_uses_eight_buckets_until_the_seventh_insert() {
        let mut e = Engine::new().unwrap();
        let entries = ["A", "I", "B", "J", "C", "K", "D", "L"].map(|s| {
            let key = e.new_string(s).unwrap();
            (key, key)
        });
        for (n, capacity) in [(5, 8), (6, 8), (7, 16), (8, 16)] {
            let map = empty(&mut e);
            // Emulate the constructor's tableSizeFor(5) before the first put.
            *e.java_instances
                .values
                .get_mut(&map)
                .unwrap()
                .fields
                .get_mut(&(MAP.into(), "threshold".into(), "I".into()))
                .unwrap() = Value::Int(8);
            populate(&mut e, map, &entries[..n]).unwrap();
            let table = check_map(&e, map, n as i32, capacity * 3 / 4);
            assert_eq!(arrays::length(&e, table).unwrap(), capacity as usize);
            for &(key, value) in &entries[..n] {
                assert_eq!(lookup(&mut e, map, key).unwrap(), Some(value));
            }
        }
    }

    #[test]
    fn malformed_or_duplicate_entries_leave_the_empty_table_unpublished() {
        let mut e = Engine::new().unwrap();
        let map = empty(&mut e);
        let [key, equal, blank] = ["UTF-8", "UTF-8", ""].map(|s| e.new_string(s).unwrap());
        assert_ne!(key, equal);
        populate(&mut e, map, &[]).unwrap();
        assert_eq!(check_map(&e, map, 0, 0), 0);
        for pair in [(key, key), (equal, key), (blank, key), (map, key), (0, key)] {
            assert!(populate(&mut e, map, &[(key, map), pair]).is_err());
            assert_eq!(check_map(&e, map, 0, 0), 0);
        }
        assert!(populate(&mut e, map, &[(equal, 0)]).is_err());
        let too_many = ["a", "b", "c", "d", "e", "f", "g", "h", "i"]
            .map(|name| (e.new_string(name).unwrap(), map));
        assert!(populate(&mut e, map, &too_many).is_err());
        assert_eq!(check_map(&e, map, 0, 0), 0);
    }
}
