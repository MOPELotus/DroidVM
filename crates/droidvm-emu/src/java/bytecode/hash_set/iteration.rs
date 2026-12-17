//! Android 16 HashSet.java:181–183, HashMap.java:990,1579–1627 and
//! LinkedHashMap.java:730,1041–1085. hasNext observes the saved next
//! position. next checks for structural changes before checking exhaustion.
use super::{linked, Construction, Engine, Error, HashMap, MemberReference, Returned, SET};
use crate::java::{
    bootstrap::charset::table::mutation,
    bytecode::Register,
    constructors::{assign, class_value::construct, throwable},
    linking::{virtual_method, Dispatch},
    values::Value,
};
pub(super) const BASE: &str = "java/util/HashMap$HashIterator";
pub(super) const KEY: &str = "java/util/HashMap$KeyIterator";
pub(super) const LINKED_BASE: &str = "java/util/LinkedHashMap$LinkedHashIterator";
pub(super) const LINKED_KEY: &str = "java/util/LinkedHashMap$LinkedKeyIterator";
const MAP: &str = "java/util/HashMap";
const LINKED_MAP: &str = "java/util/LinkedHashMap";
const ENTRY: &str = "java/util/LinkedHashMap$Entry";
const LINK: &str = "Ljava/util/LinkedHashMap$Entry;";

#[derive(Clone, Debug, Default)]
pub(in crate::java) struct Iterations {
    versions: HashMap<u64, u32>,
    plain: HashMap<u64, Cursor>,
}
impl Iterations {
    pub(super) fn changed(&mut self, set: u64, changes: usize) {
        let version = self.versions.entry(set).or_default();
        *version = version.wrapping_add(changes as u32);
    }
    fn version(&self, set: u64) -> u32 {
        self.versions.get(&set).copied().unwrap_or(0)
    }
}
#[derive(Clone, Debug)]
struct Cursor {
    set: u64,
    expected: u32,
    index: usize,
    limit: usize,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid set iterator state".into())
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    interface: bool,
) -> Result<Option<Returned>, Error> {
    let Some(receiver) = e.java_instances.values.get(&id) else {
        return Ok(None);
    };
    let class = receiver.class.as_str();
    let creation = match (target.name.as_str(), target.descriptor.as_str()) {
        ("iterator", "()Ljava/util/Iterator;") if matches!(class, SET | linked::CLASS) => true,
        ("hasNext", "()Z") | ("next", "()Ljava/lang/Object;")
            if matches!(class, KEY | LINKED_KEY) =>
        {
            false
        }
        _ => return Ok(None),
    };
    if !args.is_empty() || receiver.construction != Construction::Complete {
        return Err(invalid());
    }
    let is_linked = matches!(class, linked::CLASS | LINKED_KEY);
    let selected = if creation {
        SET
    } else if target.name == "next" {
        if is_linked {
            LINKED_KEY
        } else {
            KEY
        }
    } else if is_linked {
        LINKED_BASE
    } else {
        BASE
    };
    let mode = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (owner, _) = virtual_method(e, caller, target, id, mode)?;
    if owner != selected || !super::declared(e, selected, &target.name, &target.descriptor)? {
        return Err(Error::InvalidJavaMethod(
            "set iterator dispatch mismatch".into(),
        ));
    }
    if creation {
        let iter = if is_linked {
            new_linked(e, id)?
        } else {
            new_plain(e, id)?
        };
        return Ok(Some(Returned::Reference(iter)));
    }
    let has_next = target.name == "hasNext";
    if is_linked {
        step_linked(e, id, has_next)
    } else {
        step_plain(e, id, has_next)
    }
    .map(Some)
}

fn field<'a>(
    e: &'a Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<&'a Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .ok_or_else(invalid)
}
fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, owner, name, ty)? {
        Value::Reference(value) => Ok(*value),
        _ => Err(invalid()),
    }
}

fn check_next(e: &mut Engine, modified: bool, has_next: bool) -> Result<(), Error> {
    let exception = if modified {
        "java/util/ConcurrentModificationException"
    } else if !has_next {
        "java/util/NoSuchElementException"
    } else {
        return Ok(());
    };
    Err(Error::UncaughtJavaException {
        object: throwable::from_reference(e, exception, 0)?,
    })
}

// The existing VM HashSet keeps elements in a side table. The iterator
// retains only a cursor and a version, not a snapshot of the elements.
fn new_plain(e: &mut Engine, set: u64) -> Result<u64, Error> {
    let map = reference(e, set, SET, "map", "Ljava/util/HashMap;")?;
    if !e
        .java_instances
        .values
        .get(&map)
        .is_some_and(|v| v.class == MAP && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let id = construct(e, &[BASE, KEY], |e, id, owner| {
        if owner == BASE {
            assign(
                e,
                id,
                BASE,
                "this$0",
                "Ljava/util/HashMap;",
                Value::Reference(map),
            )?;
        }
        Ok(())
    })?;
    let state = &mut e.java_methods.set_iteration;
    state.plain.insert(
        id,
        Cursor {
            set,
            index: 0,
            expected: state.version(set),
            limit: e.hash_set_elements.get(&set).map_or(0, Vec::len),
        },
    );
    Ok(id)
}
fn step_plain(e: &mut Engine, id: u64, has_next: bool) -> Result<Returned, Error> {
    let state = &e.java_methods.set_iteration;
    let cursor = state.plain.get(&id).ok_or_else(invalid)?;
    let available = cursor.index < cursor.limit;
    if has_next {
        return Ok(Returned::Word(u32::from(available)));
    }
    check_next(e, cursor.expected != state.version(cursor.set), available)?;
    let cursor = e
        .java_methods
        .set_iteration
        .plain
        .get_mut(&id)
        .ok_or_else(invalid)?;
    let value = e
        .hash_set_elements
        .get(&cursor.set)
        .and_then(|values| values.get(cursor.index))
        .copied()
        .ok_or_else(invalid)?;
    cursor.index += 1;
    Ok(Returned::Reference(value))
}

fn new_linked(e: &mut Engine, set: u64) -> Result<u64, Error> {
    let map = linked::backing(e, set)?;
    let expected = mutation::integer(e, map, MAP, "modCount")?;
    let head = reference(e, map, LINKED_MAP, "head", LINK)?;
    construct(e, &[LINKED_BASE, LINKED_KEY], |e, id, owner| {
        if owner == LINKED_BASE {
            assign(
                e,
                id,
                owner,
                "this$0",
                "Ljava/util/LinkedHashMap;",
                Value::Reference(map),
            )?;
            assign(e, id, owner, "expectedModCount", "I", Value::Int(expected))?;
            assign(e, id, owner, "reversed", "Z", Value::Boolean(false))?;
            assign(e, id, owner, "next", LINK, Value::Reference(head))?;
            assign(e, id, owner, "current", LINK, Value::Reference(0))?;
        }
        Ok(())
    })
}

fn step_linked(e: &mut Engine, id: u64, has_next: bool) -> Result<Returned, Error> {
    let next = reference(e, id, LINKED_BASE, "next", LINK)?;
    if has_next {
        return Ok(Returned::Word(u32::from(next != 0)));
    }
    let map = reference(e, id, LINKED_BASE, "this$0", "Ljava/util/LinkedHashMap;")?;
    let Value::Int(expected) = field(e, id, LINKED_BASE, "expectedModCount", "I")? else {
        return Err(invalid());
    };
    let modified = mutation::integer(e, map, MAP, "modCount")? != *expected;
    check_next(e, modified, next != 0)?;
    if field(e, id, LINKED_BASE, "reversed", "Z")? != &Value::Boolean(false)
        || e.java_instances
            .values
            .get(&next)
            .is_none_or(|v| v.class != ENTRY)
    {
        return Err(invalid());
    }
    let key = reference(
        e,
        next,
        "java/util/HashMap$Node",
        "key",
        "Ljava/lang/Object;",
    )?;
    let after = reference(e, next, ENTRY, "after", LINK)?;
    assign(e, id, LINKED_BASE, "current", LINK, Value::Reference(next))?;
    assign(e, id, LINKED_BASE, "next", LINK, Value::Reference(after))?;
    Ok(Returned::Reference(key))
}

#[cfg(test)]
mod tests;
