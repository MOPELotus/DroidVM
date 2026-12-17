//! Android 16 ConcurrentHashMap.java:1010–1076,1101–1180,2296–2362.
//! Synchronous ordinary-bin mutation under exclusive Engine access without
//! guest scheduling points. Only uncontended execution is modeled.
use super::{
    arrays, fields, reference, unsupported, Construction, Engine, Error, MemberReference, Operand,
    MAP, NODE,
};
use crate::java::{constructors::class_value::construct, monitor};
use crate::strings;
use std::sync::atomic::{fence, Ordering};
#[cfg(test)]
mod tests;
mod transfer;

const OBJ: &str = "Ljava/lang/Object;";
const NODE_T: &str = "Ljava/util/concurrent/ConcurrentHashMap$Node;";
const TABLE: &str = "[Ljava/util/concurrent/ConcurrentHashMap$Node;";

fn write(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
    value: Operand,
) -> Result<(), Error> {
    let kind = match value {
        Operand::Word(_) => 0,
        Operand::Wide(_) => 1,
        Operand::Reference(_) => 2,
    };
    fields::write_instance(
        e,
        owner,
        "<init>",
        &MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: ty.into(),
        },
        kind,
        id,
        value,
    )
}
fn set_int(e: &mut Engine, map: u64, name: &str, n: u32) -> Result<(), Error> {
    write(e, map, MAP, name, "I", Operand::Word(n))
}
fn put_slot(e: &mut Engine, table: u64, i: i32, id: u64) -> Result<(), Error> {
    fence(Ordering::Release);
    arrays::put_reference(e, table, i, id)
}

#[derive(Clone, Copy)]
struct Entry {
    id: u64,
    hash: u32,
    key: u64,
    value: u64,
    next: u64,
}

fn chain(e: &mut Engine, mut id: u64) -> Result<Vec<Entry>, Error> {
    let mut nodes = Vec::new();
    while id != 0 {
        if nodes.len() >= 8
            || !e
                .java_instances
                .values
                .get(&id)
                .is_some_and(|o| o.class == NODE && o.construction == Construction::Complete)
        {
            return Err(unsupported("unsupported startup map bin"));
        }
        let Operand::Word(hash) = super::read(e, id, NODE, "hash", "I")? else {
            return Err(unsupported("invalid startup node hash"));
        };
        let key = reference(e, id, NODE, "key", OBJ)?;
        let value = reference(e, id, NODE, "val", OBJ)?;
        if hash > i32::MAX as u32 || value == 0 {
            return Err(unsupported("expected ordinary non-null node"));
        }
        super::key_hash(e, key)?;
        let next = reference(e, id, NODE, "next", NODE_T)?;
        nodes.push(Entry {
            id,
            hash,
            key,
            value,
            next,
        });
        id = next;
    }
    Ok(nodes)
}

fn new_node(e: &mut Engine, hash: u32, key: u64, value: u64, next: u64) -> Result<u64, Error> {
    construct(e, &[NODE], |e, id, _| {
        write(e, id, NODE, "hash", "I", Operand::Word(hash))?;
        write(e, id, NODE, "key", OBJ, Operand::Reference(key))?;
        write(e, id, NODE, "val", OBJ, Operand::Reference(value))?;
        if next != 0 {
            write(e, id, NODE, "next", NODE_T, Operand::Reference(next))?;
        }
        Ok(())
    })
}

pub(super) fn table(e: &mut Engine, map: u64, insert: bool) -> Result<(u64, u32), Error> {
    let tab = reference(e, map, MAP, "table", TABLE)?;
    let Operand::Word(ctl) = super::read(e, map, MAP, "sizeCtl", "I")? else {
        return Err(unsupported("invalid map control"));
    };
    if ctl > i32::MAX as u32
        || reference(e, map, MAP, "nextTable", TABLE)? != 0
        || reference(
            e,
            map,
            MAP,
            "counterCells",
            "[Ljava/util/concurrent/ConcurrentHashMap$CounterCell;",
        )? != 0
    {
        return Err(unsupported("map is not an uncontended startup table"));
    }
    if tab != 0 || !insert {
        return Ok((tab, ctl));
    }
    let capacity = if ctl == 0 { 16 } else { ctl };
    set_int(e, map, "sizeCtl", u32::MAX)?;
    let result = arrays::allocate(e, MAP, TABLE, capacity as i32);
    if result.is_err() {
        set_int(e, map, "sizeCtl", ctl)?;
    }
    let id = result?;
    write(e, map, MAP, "table", TABLE, Operand::Reference(id))?;
    let threshold = capacity - (capacity >> 2);
    set_int(e, map, "sizeCtl", threshold)?;
    Ok((id, threshold))
}

fn set_link(
    e: &mut Engine,
    table: u64,
    index: i32,
    previous: Option<&Entry>,
    next: u64,
) -> Result<(), Error> {
    if let Some(prev) = previous {
        write(e, prev.id, NODE, "next", NODE_T, Operand::Reference(next))
    } else {
        put_slot(e, table, index, next)
    }
}

pub(in crate::java) fn change(
    e: &mut Engine,
    map: u64,
    key: u64,
    value: Option<u64>,
) -> Result<u64, Error> {
    if !strings::is_string(e, key) || value.is_some_and(|v| !strings::is_string(e, v)) {
        return Err(unsupported("expected private map and string operands"));
    }
    change_ordinary(e, map, key, value)
}
pub(super) fn change_ordinary(
    e: &mut Engine,
    map: u64,
    key: u64,
    value: Option<u64>,
) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&map)
        .is_some_and(|o| o.class == MAP && o.construction == Construction::Complete)
    {
        return Err(unsupported("expected private map and string operands"));
    }
    let hash = super::spread(super::key_hash(e, key)?);
    let (tab, ctl) = table(e, map, value.is_some())?;
    if tab == 0 {
        return Ok(0);
    }
    if arrays::descriptor(e, tab) != Some(TABLE) {
        return Err(unsupported("invalid map table type"));
    }
    let n = arrays::length(e, tab)? as u32;
    if !n.is_power_of_two() || ctl != n - (n >> 2) {
        return Err(unsupported("invalid startup table capacity"));
    }
    let index = ((n - 1) & hash) as i32;
    let head = arrays::get_reference(e, tab, index)?;
    fence(Ordering::Acquire);
    if head != 0 {
        monitor::check_synchronized(e, head)?;
    }
    let nodes = chain(e, head)?;
    let mut old = 0;
    for (i, node) in nodes.iter().enumerate() {
        if hash == node.hash && super::keys_equal(e, key, node.key)? {
            if let Some(v) = value {
                if i >= 7 {
                    return Err(unsupported("startup map requires treeifyBin"));
                }
                write(e, node.id, NODE, "val", OBJ, Operand::Reference(v))?;
                return Ok(node.value);
            }
            set_link(e, tab, index, nodes[..i].last(), node.next)?;
            old = node.value;
            break;
        }
    }
    if let Some(v) = value {
        if nodes.len() >= 8 {
            return Err(unsupported("startup map requires treeifyBin"));
        }
        let node = new_node(e, hash, key, v, 0)?;
        set_link(e, tab, index, nodes.last(), node)?;
    } else if old == 0 {
        return Ok(0);
    }
    let Operand::Wide(base) = fields::read_instance(
        e,
        MAP,
        &MemberReference {
            owner: format!("L{MAP};"),
            name: "baseCount".into(),
            descriptor: "J".into(),
        },
        1,
        map,
    )?
    else {
        return Err(unsupported("invalid startup map count"));
    };
    let count = if value.is_some() {
        base.checked_add(1)
    } else {
        base.checked_sub(1)
    }
    .ok_or_else(|| unsupported("startup map count overflow"))?;
    write(e, map, MAP, "baseCount", "J", Operand::Wide(count))?;
    if value.is_some() && count >= u64::from(ctl) && n < 1 << 30 {
        transfer::grow(e, map, tab, n)?;
    }
    Ok(old)
}
