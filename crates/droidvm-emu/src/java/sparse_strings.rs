//! Android 16 SparseArray.java:258–282 and GrowingArrayUtils.java:211.
//! Internal string cache. The caller holds the enclosing `StringBlock` lock.
use super::{arrays, constructors::assign, instances::Construction, values::Value};
use crate::{Engine, Error};

const OWNER: &str = "android/util/SparseArray";
const KEYS: &str = "[I";
const VALUES: &str = "[Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid SparseArray string cache".into())
}

#[derive(Clone, Copy)]
struct Storage {
    keys: u64,
    values: u64,
    size: i32,
    capacity: usize,
    deleted: u64,
}

fn storage(e: &Engine, id: u64) -> Result<Storage, Error> {
    let object = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.class == OWNER && o.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let field = |name: &str, ty: &str| object.fields.get(&(OWNER.into(), name.into(), ty.into()));
    match field("mGarbage", "Z") {
        Some(Value::Boolean(false) | Value::Int(0)) => {}
        Some(Value::Boolean(true) | Value::Int(1)) => {
            return Err(Error::JavaLinkingUnavailable(
                "SparseArray garbage collection".into(),
            ))
        }
        _ => return Err(invalid()),
    }
    let (Some(&Value::Reference(keys)), Some(&Value::Reference(values)), Some(&Value::Int(size))) = (
        field("mKeys", KEYS),
        field("mValues", VALUES),
        field("mSize", "I"),
    ) else {
        return Err(invalid());
    };
    let Some(&Value::Reference(deleted)) = e
        .java_methods
        .classes
        .get(OWNER)
        .filter(|c| c.source.is_none())
        .and_then(|c| {
            c.fields
                .get(&("DELETED".into(), "Ljava/lang/Object;".into()))
        })
    else {
        return Err(invalid());
    };
    let capacity = arrays::length(e, keys)?;
    if deleted == 0
        || size < 0
        || size as usize > capacity
        || arrays::length(e, values)? != capacity
        || arrays::descriptor(e, keys) != Some(KEYS)
        || arrays::descriptor(e, values) != Some(VALUES)
    {
        return Err(invalid());
    }
    Ok(Storage {
        keys,
        values,
        size,
        capacity,
        deleted,
    })
}

impl Storage {
    fn key(self, e: &Engine, at: i32) -> Result<i32, Error> {
        let (_, bytes) = arrays::element(e, self.keys, at)?;
        Ok(i32::from_le_bytes(bytes.try_into().map_err(|_| invalid())?))
    }

    fn locate(self, e: &Engine, key: i32) -> Result<(i32, bool), Error> {
        let (mut lo, mut hi) = (0, self.size);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.key(e, mid)?.cmp(&key) {
                std::cmp::Ordering::Equal => return Ok((mid, true)),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        Ok((lo, false))
    }

    fn value(self, e: &Engine, at: i32) -> Result<u64, Error> {
        let value = arrays::get_reference(e, self.values, at)?;
        if value == self.deleted {
            return Err(Error::JavaLinkingUnavailable(
                "SparseArray deleted entry".into(),
            ));
        }
        Ok(value)
    }
}

pub(super) fn get(e: &Engine, id: u64, key: i32) -> Result<u64, Error> {
    let s = storage(e, id)?;
    let (at, found) = s.locate(e, key)?;
    if found {
        s.value(e, at)
    } else {
        Ok(0)
    }
}

pub(super) fn put(e: &mut Engine, id: u64, key: i32, value: u64) -> Result<(), Error> {
    let s = storage(e, id)?;
    if value == s.deleted
        || !super::is_reference_or_null(e, value)
        || e.java_instances
            .values
            .get(&value)
            .is_some_and(|v| v.construction != Construction::Complete)
    {
        return Err(invalid());
    }
    let (at, found) = s.locate(e, key)?;
    if found {
        s.value(e, at)?;
        return arrays::put_reference(e, s.values, at, value);
    }
    let grow = s.size as usize == s.capacity;
    let (keys, values) = if grow {
        let capacity = if s.size <= 4 {
            8
        } else {
            s.size.checked_mul(2).ok_or_else(invalid)?
        };
        (
            arrays::allocate(e, OWNER, KEYS, capacity)?,
            arrays::allocate(e, OWNER, VALUES, capacity)?,
        )
    } else {
        (s.keys, s.values)
    };
    // Copy backwards so the suffix can move in place when capacity suffices.
    let first = if grow { 0 } else { at };
    for i in (first..s.size).rev() {
        let dest = i + i32::from(i >= at);
        let old_key = s.key(e, i)?;
        let old_value = s.value(e, i)?;
        arrays::put_element(e, keys, dest, KEYS, &old_key.to_le_bytes())?;
        arrays::put_reference(e, values, dest, old_value)?;
    }
    arrays::put_reference(e, values, at, value)?;
    arrays::put_element(e, keys, at, KEYS, &key.to_le_bytes())?;
    if grow {
        assign(e, id, OWNER, "mKeys", KEYS, Value::Reference(keys))?;
        assign(e, id, OWNER, "mValues", VALUES, Value::Reference(values))?;
    }
    assign(e, id, OWNER, "mSize", "I", Value::Int(s.size + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        let id = crate::java::bootstrap::new_default(&mut e, OWNER, "Landroid/util/SparseArray;")
            .unwrap();
        (e, id)
    }
    #[test]
    fn sorted_insert_growth_and_replacement_preserve_pairs() {
        let (mut e, id) = fixture();
        assert_eq!(get(&e, id, 0).unwrap(), 0);
        let mut items = Vec::new();
        for key in [0, 4, 1, -1, i32::MAX, i32::MIN, 7, 9, 3] {
            let value = e.new_string(&key.to_string()).unwrap();
            put(&mut e, id, key, value).unwrap();
            items.push((key, value));
            let s = storage(&e, id).unwrap();
            assert_eq!(s.capacity, if items.len() > 8 { 16 } else { 8 });
            for &(k, v) in &items {
                assert_eq!(get(&e, id, k).unwrap(), v);
            }
        }
        let before = storage(&e, id).unwrap();
        let next = e.new_string("replacement").unwrap();
        put(&mut e, id, 0, next).unwrap();
        let after = storage(&e, id).unwrap();
        assert_eq!(
            (before.keys, before.values, before.size),
            (after.keys, after.values, after.size)
        );
        assert_eq!(get(&e, id, 0).unwrap(), next);
        assert_eq!(get(&e, id, 5).unwrap(), 0);
    }

    #[test]
    fn rejects_deleted_sentinel_and_garbage_without_growing() {
        let (mut e, id) = fixture();
        let s = storage(&e, id).unwrap();
        assert!(put(&mut e, id, 1, s.deleted).is_err());
        assert!(put(&mut e, id, 1, u64::MAX).is_err());
        assert_eq!(storage(&e, id).unwrap().capacity, 0);
        assign(&mut e, id, OWNER, "mGarbage", "Z", Value::Boolean(true)).unwrap();
        assert!(get(&e, id, 1).is_err());
        assert!(put(&mut e, id, 1, 0).is_err());
    }
}
