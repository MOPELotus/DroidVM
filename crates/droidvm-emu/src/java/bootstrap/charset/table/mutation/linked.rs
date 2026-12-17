//! Android 16 LinkedHashMap.java:223–229,252–273,298–303.
//! Ordinary entries support insertion and access order.
use super::{assign, invalid, Value, NODE, OBJECT};
use crate::java::constructors::class_value::construct;
use crate::{Engine, Error};

pub(super) const MAP: &str = "java/util/LinkedHashMap";
pub(super) const ENTRY: &str = "java/util/LinkedHashMap$Entry";
const LINK: &str = "Ljava/util/LinkedHashMap$Entry;";

pub(super) fn append(
    e: &mut Engine,
    map: u64,
    hash: i32,
    key: u64,
    value: u64,
) -> Result<u64, Error> {
    let obj = super::super::complete(e, map, MAP)?;
    let tail = super::super::reference(obj, "tail", LINK)?;
    if tail != 0 {
        let prev = super::super::complete(e, tail, ENTRY)?;
        if super::super::reference(prev, "after", LINK)? != 0 {
            return Err(invalid("unexpected LinkedHashMap tail successor"));
        }
    }
    let id = construct(e, &[NODE, ENTRY], |e, id, owner| {
        if owner == NODE {
            assign(e, id, NODE, "hash", "I", Value::Int(hash))?;
            assign(e, id, NODE, "key", OBJECT, Value::Reference(key))?;
            assign(e, id, NODE, "value", OBJECT, Value::Reference(value))?;
        }
        Ok(())
    })?;
    if tail == 0 {
        assign(e, map, MAP, "head", LINK, Value::Reference(id))?;
    } else {
        assign(e, id, ENTRY, "before", LINK, Value::Reference(tail))?;
        assign(e, tail, ENTRY, "after", LINK, Value::Reference(id))?;
    }
    assign(e, map, MAP, "tail", LINK, Value::Reference(id))?;
    Ok(id)
}

// LinkedHashMap.afterNodeRemoval (Android 16 lines 326–338). Validate both
// neighbors before changing any links, including the map's head and tail.
pub(super) fn unlink(e: &mut Engine, map: u64, id: u64) -> Result<(), Error> {
    use super::super::{complete, reference};
    let node = complete(e, id, ENTRY)?;
    let before = reference(node, "before", LINK)?;
    let after = reference(node, "after", LINK)?;
    let prev = if before == 0 {
        (map, MAP, "head")
    } else {
        (before, ENTRY, "after")
    };
    let next = if after == 0 {
        (map, MAP, "tail")
    } else {
        (after, ENTRY, "before")
    };
    for (object, owner, name) in [prev, next] {
        if object == id || reference(complete(e, object, owner)?, name, LINK)? != id {
            return Err(invalid("inconsistent LinkedHashMap order"));
        }
    }
    assign(e, id, ENTRY, "before", LINK, Value::Reference(0))?;
    assign(e, id, ENTRY, "after", LINK, Value::Reference(0))?;
    assign(e, prev.0, prev.1, prev.2, LINK, Value::Reference(after))?;
    assign(e, next.0, next.1, next.2, LINK, Value::Reference(before))
}

// LinkedHashMap.java:354–378,552–558. Reuse the existing node, leaving
// its hash bin and key identity untouched. Tail accesses are not structural.
pub(super) fn after_access(e: &mut Engine, map: u64, id: u64, mods: i32) -> Result<(), Error> {
    use super::super::{complete, field, reference};
    let obj = complete(e, map, MAP)?;
    if field(obj, "accessOrder", "Z")? != Value::Boolean(true) {
        return Ok(());
    }
    let tail = reference(obj, "tail", LINK)?;
    if id == tail {
        return Ok(());
    }
    if reference(complete(e, tail, ENTRY)?, "after", LINK)? != 0 {
        return Err(invalid("inconsistent LinkedHashMap tail"));
    }
    unlink(e, map, id)?;
    assign(e, tail, ENTRY, "after", LINK, Value::Reference(id))?;
    assign(e, id, ENTRY, "before", LINK, Value::Reference(tail))?;
    assign(e, map, MAP, "tail", LINK, Value::Reference(id))?;
    assign(
        e,
        map,
        super::MAP,
        "modCount",
        "I",
        Value::Int(mods.wrapping_add(1)),
    )
}
