//! ArrayMap.indexOf and put for the initially empty Parcelling.Cache.
//! Class keys and the first string entry in a fresh bundle or application map.
use super::{allocate_storage, reference, MAP, OBJECTS};
use crate::java::{arrays, constructors::assign, instances::Construction, values::Value};
use crate::{Engine, Error};

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid bootstrap ArrayMap storage".into())
}

struct Table {
    hashes: u64,
    entries: u64,
    size: i32,
    capacity: i32,
}

impl Table {
    fn read(e: &Engine, id: u64) -> Result<Self, Error> {
        let m = e
            .java_instances
            .values
            .get(&id)
            .filter(|v| v.class == MAP && v.construction == Construction::Complete)
            .ok_or_else(invalid)?;
        let field = |name: &str, ty: &str| m.fields.get(&(MAP.into(), name.into(), ty.into()));
        let (
            Some(&Value::Reference(hashes)),
            Some(&Value::Reference(entries)),
            Some(&Value::Int(size)),
        ) = (
            field("mHashes", "[I"),
            field("mArray", OBJECTS),
            field("mSize", "I"),
        )
        else {
            return Err(invalid());
        };
        let capacity = i32::try_from(arrays::length(e, hashes)?).map_err(|_| invalid())?;
        if arrays::descriptor(e, hashes) != Some("[I")
            || arrays::descriptor(e, entries) != Some(OBJECTS)
            || !(0..=capacity).contains(&size)
            || capacity.checked_mul(2).ok_or_else(invalid)?
                != i32::try_from(arrays::length(e, entries)?).map_err(|_| invalid())?
            || hashes == reference(e, MAP, "EMPTY_IMMUTABLE_INTS", "[I")?
        {
            return Err(invalid());
        }
        Ok(Self {
            hashes,
            entries,
            size,
            capacity,
        })
    }

    fn hash(&self, e: &Engine, i: i32) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(
            arrays::element(e, self.hashes, i)?
                .1
                .try_into()
                .map_err(|_| invalid())?,
        ))
    }

    fn write(&self, e: &mut Engine, i: i32, hash: u32, key: u64, value: u64) -> Result<(), Error> {
        arrays::put_element(e, self.hashes, i, "[I", &hash.to_le_bytes())?;
        arrays::put_reference(e, self.entries, 2 * i, key)?;
        arrays::put_reference(e, self.entries, 2 * i + 1, value)
    }
}

fn validate_value(e: &Engine, key: u64, value: u64) -> Result<u64, Error> {
    if !e.java_instances.values.get(&value).is_some_and(|v| {
        v.construction == Construction::Complete
            && crate::java::types::mirror_name(e, key) == Some(&v.class)
    }) {
        return Err(invalid());
    }
    Ok(value)
}

pub(in crate::java::bootstrap) fn first_string_entry(
    e: &mut Engine,
    id: u64,
    key: u64,
    value: u64,
) -> Result<(), Error> {
    let mut t = Table::read(e, id)?;
    if t.size != 0 {
        return Err(invalid());
    }
    let hash = crate::strings::hash_code(e, key)?;
    if t.capacity == 0 {
        (t.hashes, t.entries) = allocate_storage(e, 4)?;
    }
    t.write(e, 0, hash, key, value)?;
    if t.capacity == 0 {
        assign(e, id, MAP, "mHashes", "[I", Value::Reference(t.hashes))?;
        assign(e, id, MAP, "mArray", OBJECTS, Value::Reference(t.entries))?;
    }
    assign(e, id, MAP, "mSize", "I", Value::Int(1))
}

pub(in crate::java::bootstrap) fn get_or_insert(
    e: &mut Engine,
    id: u64,
    key: u64,
    create: impl FnOnce(&mut Engine) -> Result<u64, Error>,
) -> Result<u64, Error> {
    let mut t = Table::read(e, id)?;
    let hash = e.class_identity_hash(key)?;
    let mut at = 0;
    while at < t.size {
        let h = t.hash(e, at)?;
        if h > hash {
            break;
        }
        if h == hash && arrays::get_reference(e, t.entries, at * 2)? == key {
            return validate_value(e, key, arrays::get_reference(e, t.entries, at * 2 + 1)?);
        }
        at += 1;
    }
    if t.size == t.capacity && t.capacity != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "growing a populated class cache".into(),
        ));
    }
    let value = create(e)?;
    validate_value(e, key, value)?;
    if t.capacity == 0 {
        (t.hashes, t.entries) = allocate_storage(e, 4)?;
        assign(e, id, MAP, "mHashes", "[I", Value::Reference(t.hashes))?;
        assign(e, id, MAP, "mArray", OBJECTS, Value::Reference(t.entries))?;
    }
    for i in (at..t.size).rev() {
        let h = t.hash(e, i)?;
        let old_key = arrays::get_reference(e, t.entries, i * 2)?;
        let old_value = arrays::get_reference(e, t.entries, i * 2 + 1)?;
        t.write(e, i + 1, h, old_key, old_value)?;
    }
    t.write(e, at, hash, key, value)?;
    assign(e, id, MAP, "mSize", "I", Value::Int(t.size + 1))?;
    Ok(value)
}
