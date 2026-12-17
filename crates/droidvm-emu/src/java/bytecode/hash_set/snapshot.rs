//! Android 16 libcore HashSet.java, LinkedHashMap.java and Collections.EmptySet.
//! Only exact, fully constructed sets whose iteration order is modeled here.
use super::{linked, order, republish, Construction, Engine, Error, MAX_ELEMENTS, SET};
use crate::java::{
    bootstrap::{self, charset::table::mutation},
    values::Value,
};
use crate::strings;
use std::collections::HashSet;

const MAP: &str = "java/util/LinkedHashMap";
const ENTRY: &str = "java/util/LinkedHashMap$Entry";
const LINK: &str = "Ljava/util/LinkedHashMap$Entry;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid set snapshot".into())
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete
                && v.class == if owner == MAP { MAP } else { ENTRY }
        })
        .ok_or_else(invalid)?;
    match instance.fields.get(&(owner.into(), name.into(), ty.into())) {
        Some(Value::Reference(r)) => Ok(*r),
        _ => Err(invalid()),
    }
}

fn linked_order(e: &Engine, id: u64) -> Result<Vec<u64>, Error> {
    let map = linked::backing(e, id)?;
    let count = mutation::integer(e, map, "java/util/HashMap", "size")?;
    let size = usize::try_from(count).map_err(|_| invalid())?;
    if size > MAX_ELEMENTS {
        return Err(Error::Allocation("set element budget exceeded".into()));
    }
    let mut result = Vec::with_capacity(size);
    let mut node = reference(e, map, MAP, "head", LINK)?;
    let mut prev = 0;
    for _ in 0..size {
        if reference(e, node, ENTRY, "before", LINK)? != prev {
            return Err(invalid());
        }
        result.push(reference(
            e,
            node,
            "java/util/HashMap$Node",
            "key",
            "Ljava/lang/Object;",
        )?);
        prev = node;
        node = reference(e, node, ENTRY, "after", LINK)?;
    }
    if node != 0 || reference(e, map, MAP, "tail", LINK)? != prev {
        return Err(invalid());
    }
    Ok(result)
}

pub(in crate::java) fn elements(e: &Engine, id: u64) -> Result<Vec<u64>, Error> {
    let set = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    if !e
        .java_methods
        .classes
        .get(&set.class)
        .is_some_and(|c| c.source.is_none() && c.bootstrap_shape.is_some())
    {
        return Err(invalid());
    }
    match set.class.as_str() {
        SET => Ok(order(e, id)),
        linked::CLASS => linked_order(e, id),
        "java/util/Collections$EmptySet" => Ok(Vec::new()),
        _ => Err(Error::JavaLinkingUnavailable(format!(
            "unsupported set iteration on {}",
            set.class
        ))),
    }
}

// HashSet(Collection) preserves the first representative of each equal string.
// Reject non-strings before publishing any destination object.
pub(in crate::java) fn copy_strings(e: &mut Engine, values: Vec<u64>) -> Result<u64, Error> {
    let mut distinct = Vec::new();
    let mut seen = HashSet::new();
    for id in values {
        if !strings::is_string(e, id) {
            return Err(Error::JavaLinkingUnavailable(
                "expected only non-null strings in set".into(),
            ));
        }
        if seen.insert(strings::contents(e, id)?) {
            if distinct.len() >= MAX_ELEMENTS {
                return Err(Error::Allocation("set element budget exceeded".into()));
            }
            distinct.push(id);
        }
    }
    let id = bootstrap::new_default(e, SET, "Ljava/util/HashSet;")?;
    republish(e, id, &distinct);
    Ok(id)
}
