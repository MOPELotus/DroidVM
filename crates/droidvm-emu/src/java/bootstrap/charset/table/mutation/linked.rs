//! Android 16 LinkedHashMap.java:223–229,252–273,298–303.
//! Only insertion order and ordinary (non-tree) entries are supported.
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
