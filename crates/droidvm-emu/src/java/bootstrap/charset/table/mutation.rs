//! Android 16 HashMap.putVal and HashMap.removeNode for ordinary linked bins. Includes insertion- and access-ordered `LinkedHashMap`.
mod linked;
use super::{invalid, LINK, MAP, NODE, OBJECT, TABLE};
use crate::java::{
    arrays, assignability,
    constructors::{assign, charset::node},
    instances::Instance,
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;

const PUT: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
const CONTAINS: &str = "(Ljava/lang/Object;)Z";
const GET: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("get", GET),
        ("put", PUT),
        ("containsKey", CONTAINS),
        ("remove", GET),
    ]
    .into_iter()
    .filter(move |_| matches!(owner, MAP | "java/util/Map"))
    .map(move |(name, desc)| Method {
        name: name.into(),
        descriptor: desc.into(),
        access_flags: if owner == MAP { 1 } else { 0x401 },
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != MAP
        || !matches!(
            (name, desc),
            ("get" | "remove", GET) | ("put", PUT) | ("containsKey", CONTAINS)
        )
    {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected HashMap declaration".into(),
        ));
    }
    Ok(true)
}

// Android 16 Object.java:121–123,205–207 and HashMap.java:335–337,630–660.
// APK classes include the complete declared method list. Sparse SDK profiles
// do not, so only accept a chain of DEX classes ending directly at Object.
fn inherits_identity(e: &Engine, key: u64) -> Result<bool, Error> {
    use crate::java::{bootstrap, classes, instances::Construction, object_equals};
    let Some(instance) = e
        .java_instances
        .values
        .get(&key)
        .filter(|v| v.construction == Construction::Complete)
    else {
        return Ok(false);
    };
    let mut owner = instance.class.clone();
    for _ in 0..128 {
        if owner == "java/lang/Object" {
            bootstrap::validate_object(e)?;
            return Ok(true);
        }
        let Some(class) = e.java_methods.classes.get(&owner) else {
            return Ok(false);
        };
        if class.source.is_none()
            || class.bootstrap_shape.is_some()
            || bootstrap::owns(&owner)
            || class.definition.methods.iter().any(|m| {
                matches!(
                    (m.name.as_str(), m.descriptor.as_str()),
                    ("equals", object_equals::SIGNATURE) | ("hashCode", "()I")
                )
            })
        {
            return Ok(false);
        }
        let Some(parent) = class.definition.parent.as_deref() else {
            return Ok(false);
        };
        owner = classes::name(parent)?;
    }
    Ok(false)
}

fn spread(e: &mut Engine, key: u64) -> Result<i32, Error> {
    if key == 0 {
        return Ok(0);
    }
    if strings::is_string(e, key) {
        return Ok(super::hash(e, key)? as i32);
    }
    // Class.java:191 inherits Object.equals and hashCode. Enum's final
    // implementations also use identity, including anonymous enum subclasses.
    if !crate::java::types::is_mirror(e, key)
        && !assignability::reference(e, key, "Ljava/lang/Enum;")?
        && !inherits_identity(e, key)?
    {
        return Err(Error::JavaLinkingUnavailable(
            "HashMap key needs virtual hashCode and equals".into(),
        ));
    }
    let h = e.managed_identity_hash(key)?;
    Ok((h ^ (h >> 16)) as i32)
}

// Keep inherited field ownership explicit. Subclasses with arbitrary
// newNode or afterNodeAccess overrides are outside this backend.
fn complete<'a>(e: &'a Engine, id: u64, owner: &str) -> Result<&'a Instance, Error> {
    let class = match e.java_instances.values.get(&id).map(|v| v.class.as_str()) {
        Some(linked::MAP) if owner == MAP => linked::MAP,
        Some(linked::ENTRY) if owner == NODE => linked::ENTRY,
        _ => owner,
    };
    super::complete(e, id, class)
}
fn field(obj: &Instance, name: &str, ty: &str) -> Result<Value, Error> {
    let owner = match obj.class.as_str() {
        linked::MAP => MAP,
        linked::ENTRY => NODE,
        _ => return super::field(obj, name, ty),
    };
    obj.fields
        .get(&(owner.into(), name.into(), ty.into()))
        .cloned()
        .ok_or_else(|| invalid("missing inherited map field"))
}
fn reference(obj: &Instance, name: &str, ty: &str) -> Result<u64, Error> {
    match field(obj, name, ty)? {
        Value::Reference(id) => Ok(id),
        _ => Err(invalid("invalid map reference")),
    }
}
// HashMap.java:686–707. The supported load factors have exact products
// for all power-of-two capacities. SQLiteCursor uses a load factor of one.
fn unit_load(obj: &Instance) -> Result<bool, Error> {
    match field(obj, "loadFactor", "F")? {
        Value::FloatBits(bits) if bits == 0.75_f32.to_bits() => Ok(false),
        Value::FloatBits(bits) if bits == 1.0_f32.to_bits() => Ok(true),
        _ => Err(invalid("unsupported HashMap load factor")),
    }
}
fn threshold(cap: i32, full: bool) -> i32 {
    if cap == 1 << 30 {
        i32::MAX
    } else if full {
        cap
    } else {
        cap / 2 + cap / 4
    }
}

pub(in crate::java) fn integer(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    match field(complete(e, id, owner)?, name, "I")? {
        Value::Int(n) => Ok(n),
        _ => Err(invalid("expected integer map field")),
    }
}

fn next(e: &Engine, id: u64) -> Result<u64, Error> {
    reference(complete(e, id, NODE)?, "next", LINK)
}

// Verify untouched bins before mutating links. A malformed guest list must
// not trap the VM in an unbounded traversal or publish a partial split.
fn validate_bins(e: &Engine, table: u64, cap: i32, size: i32) -> Result<(), Error> {
    let mut remaining = size;
    for index in 0..cap {
        let mut current = arrays::get_reference(e, table, index)?;
        while current != 0 {
            if remaining == 0 || integer(e, current, NODE, "hash")? & (cap - 1) != index {
                return Err(invalid("inconsistent HashMap bin"));
            }
            remaining -= 1;
            current = next(e, current)?;
        }
    }
    if remaining != 0 {
        return Err(invalid("missing HashMap nodes"));
    }
    Ok(())
}

fn resize(e: &mut Engine, map: u64, table: u64, cap: i32) -> Result<(u64, i32), Error> {
    let full = unit_load(complete(e, map, MAP)?)?;
    let capacity = if cap == 0 {
        match integer(e, map, MAP, "threshold")? {
            0 => 16,
            initial => initial,
        }
    } else {
        cap.checked_mul(2)
            .ok_or_else(|| invalid("HashMap capacity overflow"))?
    };
    let new = arrays::allocate(e, MAP, TABLE, capacity)?;
    // Keep the original nodes and the relative order in each low/high split.
    for i in 0..cap {
        let mut tails = [0; 2];
        let mut cur = arrays::get_reference(e, table, i)?;
        while cur != 0 {
            let following = next(e, cur)?;
            let high = usize::from(integer(e, cur, NODE, "hash")? & cap != 0);
            if tails[high] == 0 {
                arrays::put_reference(e, new, i + high as i32 * cap, cur)?;
            } else {
                assign(e, tails[high], NODE, "next", LINK, Value::Reference(cur))?;
            }
            tails[high] = cur;
            cur = following;
        }
        for tail in tails.into_iter().filter(|&id| id != 0) {
            assign(e, tail, NODE, "next", LINK, Value::Reference(0))?;
        }
        arrays::put_reference(e, table, i, 0)?;
    }
    assign(e, map, MAP, "table", TABLE, Value::Reference(new))?;
    assign(
        e,
        map,
        MAP,
        "threshold",
        "I",
        Value::Int(threshold(capacity, full)),
    )?;
    Ok((new, capacity))
}

pub(in crate::java) fn access(
    e: &mut Engine,
    map: u64,
    key: u64,
    put: Option<u64>,
) -> Result<u64, Error> {
    if let Some(value) = put {
        return operate(e, map, key, Operation::Put(value));
    }
    let node = operate(e, map, key, Operation::Get)?;
    if node == 0 {
        return Ok(0);
    }
    reference(complete(e, node, NODE)?, "value", OBJECT)
}

// HashMap.java:572–602. A node with a null value is still present.
pub(in crate::java) fn contains_key(e: &mut Engine, map: u64, key: u64) -> Result<bool, Error> {
    Ok(operate(e, map, key, Operation::Find)? != 0)
}

// HashMap.java:802–806. removeNode returns a node and remove exposes its old value.
pub(in crate::java) fn remove(e: &mut Engine, map: u64, key: u64) -> Result<u64, Error> {
    operate(e, map, key, Operation::Remove)
}

#[derive(Clone, Copy)]
enum Operation {
    Find,
    Get,
    Put(u64),
    Remove,
}

struct Layout {
    table: u64,
    cap: i32,
    size: i32,
    mods: i32,
    linked: bool,
}

fn layout(e: &Engine, map: u64) -> Result<Layout, Error> {
    let obj = complete(e, map, MAP)?;
    let full = unit_load(obj)?;
    let linked = obj.class == linked::MAP;
    if linked
        && (!matches!(super::field(obj, "accessOrder", "Z")?, Value::Boolean(_))
            || super::field(obj, "putMode", "I")? != Value::Int(0))
    {
        return Err(invalid("unsupported LinkedHashMap ordering"));
    }
    let table = reference(obj, "table", TABLE)?;
    let size = integer(e, map, MAP, "size")?;
    let mods = integer(e, map, MAP, "modCount")?;
    let limit = integer(e, map, MAP, "threshold")?;
    let cap = if table == 0 {
        0
    } else {
        i32::try_from(arrays::length(e, table)?).map_err(|_| invalid("map too large"))?
    };
    if (table != 0
        && (arrays::descriptor(e, table) != Some(TABLE)
            || cap.count_ones() != 1
            || limit != threshold(cap, full)))
        || (table == 0 && (size != 0 || limit < 0 || limit.count_ones() > 1))
        || !(0..=limit).contains(&size)
    {
        return Err(invalid("unsupported HashMap layout"));
    }
    Ok(Layout {
        table,
        cap,
        size,
        mods,
        linked,
    })
}

fn operate(e: &mut Engine, map: u64, key: u64, op: Operation) -> Result<u64, Error> {
    let Layout {
        mut table,
        mut cap,
        size,
        mods,
        linked,
    } = layout(e, map)?;
    let put = if let Operation::Put(value) = op {
        Some(value)
    } else {
        None
    };
    if let Some(value) = put {
        if !assignability::reference(e, value, OBJECT)? {
            return Err(invalid("invalid map value"));
        }
    }
    // getNode checks the table before it computes the hash. Looking up a
    // Class on an unallocated map must not consume an identity hash.
    if matches!(op, Operation::Find | Operation::Get) && cap == 0 {
        if !crate::java::is_reference_or_null(e, key) {
            return Err(invalid("invalid map key"));
        }
        return Ok(0);
    }
    let hash = spread(e, key)?;
    if cap == 0 {
        if put.is_none() {
            return Ok(0);
        }
        (table, cap) = resize(e, map, table, cap)?;
    }
    let index = hash & (cap - 1);
    let mut cur = arrays::get_reference(e, table, index)?;
    let mut tail = 0;
    let mut count = 0;
    while cur != 0 {
        count += 1;
        if count > size {
            return Err(invalid("cyclic HashMap bin"));
        }
        let n = complete(e, cur, NODE)?;
        let other = reference(n, "key", OBJECT)?;
        if integer(e, cur, NODE, "hash")? == hash
            && (key == other
                || (strings::is_string(e, key)
                    && strings::is_string(e, other)
                    && strings::contents(e, key)? == strings::contents(e, other)?))
        {
            if linked && matches!(op, Operation::Get | Operation::Put(_)) {
                linked::after_access(e, map, cur, mods)?;
            }
            if matches!(op, Operation::Find | Operation::Get) {
                return Ok(cur);
            }
            let old = reference(complete(e, cur, NODE)?, "value", OBJECT)?;
            if matches!(op, Operation::Remove) {
                let successor = next(e, cur)?;
                if size <= 0 || successor == cur {
                    return Err(invalid("inconsistent removal bin"));
                }
                if linked {
                    linked::unlink(e, map, cur)?;
                }
                if tail == 0 {
                    arrays::put_reference(e, table, index, successor)?;
                } else {
                    assign(e, tail, NODE, "next", LINK, Value::Reference(successor))?;
                }
                changed(e, map, mods, size - 1)?;
            } else if let Some(value) = put {
                assign(e, cur, NODE, "value", OBJECT, Value::Reference(value))?;
            }
            return Ok(old);
        }
        tail = cur;
        cur = next(e, cur)?;
    }
    let Some(value) = put else { return Ok(0) };
    if count >= 8 {
        return Err(Error::JavaLinkingUnavailable("HashMap treeifyBin".into()));
    }
    let grow = size + 1 > integer(e, map, MAP, "threshold")?;
    if grow {
        validate_bins(e, table, cap, size)?;
    }
    let id = if linked {
        linked::append(e, map, hash, key, value)?
    } else {
        node(e, hash, key, value, 0)?
    };
    if tail == 0 {
        arrays::put_reference(e, table, index, id)?;
    } else {
        assign(e, tail, NODE, "next", LINK, Value::Reference(id))?;
    }
    changed(e, map, mods, size + 1)?;
    if grow {
        resize(e, map, table, cap)?;
    }
    Ok(0)
}

fn changed(e: &mut Engine, map: u64, mods: i32, size: i32) -> Result<(), Error> {
    assign(
        e,
        map,
        MAP,
        "modCount",
        "I",
        Value::Int(mods.wrapping_add(1)),
    )?;
    assign(e, map, MAP, "size", "I", Value::Int(size))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enum_keys_use_stable_identity_and_invalid_bins_fail_before_resize() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let map = crate::java::bootstrap::new_default(&mut e, MAP, "Ljava/util/HashMap;").unwrap();
        let owner = "java/io/File$PathStatus";
        crate::java::classes::initialize_engine(&mut e, owner, 1).unwrap();
        let Value::Reference(key) = e.java_methods.classes[owner].fields
            [&("CHECKED".into(), "Ljava/io/File$PathStatus;".into())]
        else {
            panic!()
        };
        assert_ne!(key, 0);
        access(&mut e, map, key, Some(key)).unwrap();
        let hash = e.managed_identity_hash(key).unwrap();
        assert_eq!(access(&mut e, map, key, None).unwrap(), key);
        let table = reference(complete(&e, map, MAP).unwrap(), "table", TABLE).unwrap();
        let id = arrays::get_reference(&e, table, ((hash ^ (hash >> 16)) & 15) as i32).unwrap();
        assert_ne!(id, 0);
        assign(&mut e, id, NODE, "next", LINK, Value::Reference(id)).unwrap();
        assert!(validate_bins(&e, table, 16, 1).is_err());
    }

    #[test]
    fn map_replaces_equal_keys_and_preserves_collisions_across_growth() {
        let mut e = Engine::new().unwrap();
        let map = crate::java::bootstrap::new_default(&mut e, MAP, "Ljava/util/HashMap;").unwrap();
        let a = e.new_string("Aa").unwrap();
        let b = e.new_string("BB").unwrap();
        let copy = e.new_string("Aa").unwrap();
        assert_ne!(a, copy);
        assert_eq!(spread(&mut e, a).unwrap(), spread(&mut e, b).unwrap());
        assert_eq!(access(&mut e, map, a, Some(a)).unwrap(), 0);
        assert_eq!(access(&mut e, map, b, Some(b)).unwrap(), 0);
        let table = reference(complete(&e, map, MAP).unwrap(), "table", TABLE).unwrap();
        let slot = spread(&mut e, a).unwrap() & 15;
        let first = arrays::get_reference(&e, table, slot).unwrap();
        assert_eq!(access(&mut e, map, copy, Some(b)).unwrap(), a);
        assert_eq!(integer(&e, map, MAP, "modCount").unwrap(), 2);
        assert_eq!(access(&mut e, map, 0, Some(a)).unwrap(), 0);
        for i in 0..30 {
            let k = e.new_string(&format!("k{i}")).unwrap();
            access(&mut e, map, k, Some(0)).unwrap();
        }
        assert_eq!(integer(&e, map, MAP, "size").unwrap(), 33);
        assert_eq!(integer(&e, map, MAP, "threshold").unwrap(), 48);
        assert_eq!(arrays::get_reference(&e, table, slot).unwrap(), 0);
        let table = reference(complete(&e, map, MAP).unwrap(), "table", TABLE).unwrap();
        let slot = spread(&mut e, a).unwrap() & 63;
        assert_eq!(arrays::get_reference(&e, table, slot).unwrap(), first);
        assert_eq!(access(&mut e, map, 0, None).unwrap(), a);
        assert_eq!(access(&mut e, map, a, None).unwrap(), b);
        assert_eq!(access(&mut e, map, b, None).unwrap(), b);
        assert!(access(&mut e, map, map, Some(0)).is_err());
    }
}
