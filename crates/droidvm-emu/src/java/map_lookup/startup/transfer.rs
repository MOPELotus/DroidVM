//! ConcurrentHashMap.java:2429–2519. One worker drains every range.
use super::{
    arrays, chain, construct, monitor, new_node, put_slot, set_int, write, Engine, Error, Operand,
    MAP, NODE, OBJ, TABLE,
};
const FORWARD: &str = "java/util/concurrent/ConcurrentHashMap$ForwardingNode";

fn marker(e: &mut Engine, table: u64) -> Result<u64, Error> {
    construct(e, &[NODE, FORWARD], |e, id, owner| {
        if owner == NODE {
            write(e, id, NODE, "hash", "I", Operand::Word(u32::MAX))?;
            write(e, id, NODE, "key", OBJ, Operand::Reference(0))?;
            write(e, id, NODE, "val", OBJ, Operand::Reference(0))
        } else {
            write(
                e,
                id,
                FORWARD,
                "nextTable",
                TABLE,
                Operand::Reference(table),
            )
        }
    })
}

fn split(e: &mut Engine, head: u64, n: u32) -> Result<[u64; 2], Error> {
    monitor::check_synchronized(e, head)?;
    let nodes = chain(e, head)?;
    // The final run stays linked. Earlier entries are copied and prepended.
    let mut last = 0;
    for i in 1..nodes.len() {
        if (nodes[i].hash ^ nodes[last].hash) & n != 0 {
            last = i;
        }
    }
    let mut bins = [0; 2];
    bins[usize::from(nodes[last].hash & n != 0)] = nodes[last].id;
    for entry in &nodes[..last] {
        let bin = &mut bins[usize::from(entry.hash & n != 0)];
        *bin = new_node(e, entry.hash, entry.key, entry.value, *bin)?;
    }
    Ok(bins)
}

pub(super) fn grow(e: &mut Engine, map: u64, old: u64, n: u32) -> Result<(), Error> {
    let stamp = (n.leading_zeros() | (1 << 15)) << 16;
    set_int(e, map, "sizeCtl", stamp + 2)?;
    let next = arrays::allocate(e, MAP, TABLE, (2 * n) as i32)?;
    write(e, map, MAP, "nextTable", TABLE, Operand::Reference(next))?;
    set_int(e, map, "transferIndex", n)?;
    let marker = marker(e, next)?;
    let Operand::Word(cpus) = crate::java::fields::read(
        e,
        MAP,
        &super::MemberReference {
            owner: format!("L{MAP};"),
            name: "NCPU".into(),
            descriptor: "I".into(),
        },
        0,
    )?
    else {
        return Err(super::unsupported("missing map processor count"));
    };
    let stride = if cpus > 1 {
        ((n >> 3) / cpus).max(16)
    } else {
        n.max(16)
    };
    let mut upper = n;
    while upper > 0 {
        let lower = upper.saturating_sub(stride);
        set_int(e, map, "transferIndex", lower)?;
        for i in (lower..upper).rev() {
            let head = arrays::get_reference(e, old, i as i32)?;
            if head != 0 {
                let [lo, hi] = split(e, head, n)?;
                put_slot(e, next, i as i32, lo)?;
                put_slot(e, next, (i + n) as i32, hi)?;
            }
            put_slot(e, old, i as i32, marker)?;
        }
        upper = lower;
    }
    set_int(e, map, "sizeCtl", stamp + 1)?;
    write(e, map, MAP, "nextTable", TABLE, Operand::Reference(0))?;
    write(e, map, MAP, "table", TABLE, Operand::Reference(next))?;
    set_int(e, map, "sizeCtl", 2 * n - (n >> 1))
}
