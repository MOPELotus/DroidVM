//! ArrayMap.indexOf and put for the initially empty Parcelling.Cache.
//! Class keys, identity keys and signed String hashes in framework maps.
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
        Self::storage(e, id, true)
    }

    fn storage(e: &Engine, id: u64, mutable: bool) -> Result<Self, Error> {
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
            || (mutable && hashes == reference(e, MAP, "EMPTY_IMMUTABLE_INTS", "[I")?)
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
    fn copy_entry(&self, e: &mut Engine, src: i32, to: &Self, dest: i32) -> Result<(), Error> {
        let hash = self.hash(e, src)?;
        let key = arrays::get_reference(e, self.entries, 2 * src)?;
        let value = arrays::get_reference(e, self.entries, 2 * src + 1)?;
        to.write(e, dest, hash, key, value)
    }

    // ArrayMap.java:598–621. The previous arrays are full on this path.
    fn grow(&mut self, e: &mut Engine, id: u64) -> Result<(), Error> {
        let capacity = match self.size {
            0..=3 => 4,
            4..=7 => 8,
            n => n.checked_add(n >> 1).ok_or_else(invalid)?,
        };
        let (hashes, entries) = allocate_storage(e, capacity)?;
        let larger = Self {
            hashes,
            entries,
            size: self.size,
            capacity,
        };
        for i in 0..self.size {
            self.copy_entry(e, i, &larger, i)?;
        }
        super::cache::recycle_full(e, self.capacity, self.hashes, self.entries)?;
        assign(e, id, MAP, "mHashes", "[I", Value::Reference(hashes))?;
        assign(e, id, MAP, "mArray", OBJECTS, Value::Reference(entries))?;
        *self = larger;
        Ok(())
    }

    fn insert(
        &mut self,
        e: &mut Engine,
        id: u64,
        at: i32,
        hash: u32,
        key: u64,
        value: u64,
    ) -> Result<(), Error> {
        if self.size == self.capacity {
            self.grow(e, id)?;
        }
        for i in (at..self.size).rev() {
            self.copy_entry(e, i, self, i + 1)?;
        }
        self.write(e, at, hash, key, value)?;
        assign(e, id, MAP, "mSize", "I", Value::Int(self.size + 1))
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
    t.insert(e, id, 0, hash, key, value)
}

pub(in crate::java::bootstrap) fn get_or_insert(
    e: &mut Engine,
    id: u64,
    key: u64,
    create: impl FnOnce(&mut Engine) -> Result<u64, Error>,
) -> Result<u64, Error> {
    let hash = e.class_identity_hash(key)?;
    insert_if_absent(e, id, key, hash, create, |e, v| validate_value(e, key, v))
}

// ArrayMap.java:150–217,606–682. Only for keys that inherit Object's
// hashCode and equals. VM identity hashes are positive 28-bit integers.
pub(in crate::java::bootstrap) fn identity_entry(
    e: &mut Engine,
    id: u64,
    key: u64,
    value_class: &str,
    create: impl FnOnce(&mut Engine) -> Result<u64, Error>,
) -> Result<u64, Error> {
    let hash = e.managed_identity_hash(key)?;
    insert_if_absent(e, id, key, hash, create, |e, id| {
        e.java_instances
            .values
            .get(&id)
            .filter(|v| v.construction == Construction::Complete && v.class == value_class)
            .map(|_| id)
            .ok_or_else(invalid)
    })
}
pub(in crate::java::bootstrap) fn check_identity_key(e: &Engine, key: u64) -> Result<(), Error> {
    let instance = e
        .java_instances
        .values
        .get(&key)
        .filter(|o| o.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let mut owner = instance.class.clone();
    for _ in 0..e.java_methods.classes.len() {
        if owner == "java/lang/Object" {
            return Ok(());
        }
        let class = &e
            .java_methods
            .classes
            .get(&owner)
            .ok_or_else(invalid)?
            .definition;
        if class.methods.iter().any(|m| {
            matches!(
                (m.name.as_str(), m.descriptor.as_str()),
                ("hashCode", "()I") | ("equals", "(Ljava/lang/Object;)Z")
            )
        }) {
            return Err(Error::JavaLinkingUnavailable(format!(
                "ArrayMap key overrides hashCode or equals: {owner}"
            )));
        }
        owner = crate::java::classes::name(class.parent.as_deref().ok_or_else(invalid)?)?;
    }
    Err(invalid())
}

fn insert_if_absent(
    e: &mut Engine,
    id: u64,
    key: u64,
    hash: u32,
    create: impl FnOnce(&mut Engine) -> Result<u64, Error>,
    validate: impl Fn(&Engine, u64) -> Result<u64, Error>,
) -> Result<u64, Error> {
    let mut t = Table::read(e, id)?;
    let mut at = 0;
    while at < t.size {
        let h = t.hash(e, at)?;
        if h > hash {
            break;
        }
        if h == hash && arrays::get_reference(e, t.entries, at * 2)? == key {
            return validate(e, arrays::get_reference(e, t.entries, at * 2 + 1)?);
        }
        at += 1;
    }
    let value = create(e)?;
    validate(e, value)?;
    t.insert(e, id, at, hash, key, value)?;
    Ok(value)
}

// ArrayMap.java:150–217, 606–682. Java uses *signed* String hashes and puts
// a new key after the existing keys with an equal hash. A stable sort gives
// the same layout when loading an entire map of distinct manifest entries.
pub(in crate::java::bootstrap) fn string_entries(
    e: &mut Engine,
    id: u64,
    mut entries: Vec<(i32, u64, u64)>,
) -> Result<(), Error> {
    let mut table = Table::read(e, id)?;
    if table.size != 0 || table.capacity != 0 {
        return Err(invalid());
    }
    if entries.is_empty() {
        return Ok(());
    }
    let size = i32::try_from(entries.len()).map_err(|_| invalid())?;
    entries.sort_by_key(|entry| entry.0);
    (table.hashes, table.entries) = allocate_storage(e, size)?;
    for (i, (hash, key, value)) in entries.into_iter().enumerate() {
        table.write(e, i as i32, hash as u32, key, value)?;
    }
    assign(e, id, MAP, "mHashes", "[I", Value::Reference(table.hashes))?;
    assign(
        e,
        id,
        MAP,
        "mArray",
        OBJECTS,
        Value::Reference(table.entries),
    )?;
    assign(e, id, MAP, "mSize", "I", Value::Int(size))
}

pub(in crate::java::bootstrap) fn size(e: &Engine, id: u64) -> Result<i32, Error> {
    Ok(Table::storage(e, id, false)?.size)
}

pub(in crate::java::bootstrap) fn key_at(e: &Engine, id: u64, index: i32) -> Result<u64, Error> {
    let table = Table::storage(e, id, false)?;
    if !(0..table.size).contains(&index) {
        return Err(invalid());
    }
    arrays::get_reference(e, table.entries, index * 2)
}

pub(in crate::java::bootstrap) fn lookup_string(
    e: &mut Engine,
    id: u64,
    key: u64,
) -> Result<u64, Error> {
    let table = Table::storage(e, id, false)?;
    let hash = if key == 0 {
        0
    } else {
        crate::strings::hash_code(e, key)? as i32
    };
    let index = string_index(e, &table, key, hash)?;
    if index < 0 {
        return Ok(0);
    }
    arrays::get_reference(e, table.entries, index * 2 + 1)
}

// ArrayMap.java:150–190. A miss returns the complement of the insertion
// index, after all colliding keys. Keep the existing key when replacing.
fn string_index(e: &Engine, table: &Table, key: u64, hash: i32) -> Result<i32, Error> {
    let (mut low, mut high) = (0, table.size);
    while low < high {
        let mid = low + (high - low) / 2;
        if (table.hash(e, mid)? as i32) < hash {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    while low < table.size && table.hash(e, low)? as i32 == hash {
        let candidate = arrays::get_reference(e, table.entries, low * 2)?;
        if candidate == key
            || (candidate != 0
                && key != 0
                && crate::strings::contents(e, candidate)? == crate::strings::contents(e, key)?)
        {
            return Ok(low);
        }
        low += 1;
    }
    Ok(!low)
}

// ArrayMap.java:576–634. The static service trace map uses String keys.
pub(in crate::java::bootstrap) fn put_string(
    e: &mut Engine,
    id: u64,
    key: u64,
    value: u64,
) -> Result<(), Error> {
    let mut table = Table::read(e, id)?;
    let hash = if key == 0 {
        0
    } else {
        crate::strings::hash_code(e, key)?
    };
    let index = string_index(e, &table, key, hash as i32)?;
    if index >= 0 {
        return arrays::put_reference(e, table.entries, index * 2 + 1, value);
    }
    table.insert(e, id, !index, hash, key, value)
}

// ArrayMap.java:405–420,707–716. The destination is a fresh mutable
// zero-capacity map. The arrays are new but keys and values keep identity.
pub(in crate::java::bootstrap) fn copy_into_fresh(
    e: &mut Engine,
    dest: u64,
    src: u64,
) -> Result<(), Error> {
    let mut out = Table::read(e, dest)?;
    let input = Table::storage(e, src, false)?;
    if dest == src || out.size != 0 || out.capacity != 0 {
        return Err(invalid());
    }
    if input.size == 0 {
        return Ok(());
    }
    (out.hashes, out.entries) = allocate_storage(e, input.size)?;
    for i in 0..input.size {
        input.copy_entry(e, i, &out, i)?;
    }
    assign(e, dest, MAP, "mHashes", "[I", Value::Reference(out.hashes))?;
    assign(
        e,
        dest,
        MAP,
        "mArray",
        OBJECTS,
        Value::Reference(out.entries),
    )?;
    assign(e, dest, MAP, "mSize", "I", Value::Int(input.size))
}
