//! Android 16 map access for String/Integer keys and ordinary node chains.
pub(super) mod startup;
use super::{
    arrays,
    bootstrap::properties,
    constructors,
    fields::{self, Operand},
    instances::Construction,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
use std::sync::atomic::{fence, Ordering};

pub(super) const MAP: &str = "java/util/concurrent/ConcurrentHashMap";
const NODE: &str = "java/util/concurrent/ConcurrentHashMap$Node";
const DESC: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";

const PUT_DESC: &str = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
fn signatures(owner: &str) -> &'static [(&'static str, &'static str)] {
    match owner {
        MAP => &[("get", DESC), ("put", PUT_DESC)],
        properties::OWNER => &[("containsKey", "(Ljava/lang/Object;)Z")],
        _ => &[],
    }
}
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    signatures(owner).iter().map(|&(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 1,
        code: None,
    })
}

fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(reason.into())
}

pub(super) fn declared(e: &Engine, class: &str, name: &str, desc: &str) -> Result<bool, Error> {
    if !signatures(class).contains(&(name, desc)) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(unsupported("unverified map lookup"));
    }
    Ok(true)
}

fn read(e: &mut Engine, object: u64, owner: &str, name: &str, ty: &str) -> Result<Operand, Error> {
    fields::read_instance(
        e,
        MAP,
        &MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: ty.into(),
        },
        u8::from(ty != "I") * 2,
        object,
    )
}
fn reference(e: &mut Engine, object: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let Operand::Reference(id) = read(e, object, owner, name, ty)? else {
        return Err(unsupported("expected map reference"));
    };
    Ok(id)
}

pub(super) fn get(e: &mut Engine, receiver: u64, key: u64) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|v| v.class == MAP && v.construction == Construction::Complete)
    {
        return Err(unsupported("expected constructed ConcurrentHashMap"));
    }
    if key == 0 {
        return Err(Error::UncaughtJavaException {
            object: constructors::throwable::throw_null(e)?,
        });
    }
    let spread = spread(key_hash(e, key)?);
    let (table, _) = startup::table(e, receiver, false)?;
    if table == 0 {
        return Ok(0);
    }
    let n = arrays::length(e, table)?;
    if arrays::descriptor(e, table) != Some("[Ljava/util/concurrent/ConcurrentHashMap$Node;")
        || !n.is_power_of_two()
    {
        return Err(unsupported("invalid map table"));
    }
    let mut node = arrays::get_reference(e, table, ((n - 1) & spread as usize) as i32)?;
    // tabAt uses Unsafe.getReferenceAcquire. Subsequent volatile reads
    // use the same field access path as managed code.
    fence(Ordering::Acquire);
    let mut remaining = e.java_instances.values.len();
    while node != 0 {
        if remaining == 0 {
            return Err(unsupported("cycle in map bin"));
        }
        remaining -= 1;
        if !e
            .java_instances
            .values
            .get(&node)
            .is_some_and(|v| v.class == NODE && v.construction == Construction::Complete)
        {
            return Err(unsupported("unsupported map node kind"));
        }
        let Operand::Word(stored) = read(e, node, NODE, "hash", "I")? else {
            return Err(unsupported("invalid node hash"));
        };
        if stored > i32::MAX as u32 {
            return Err(unsupported("special map bin requires Node.find"));
        }
        if stored == spread {
            let other = reference(e, node, NODE, "key", "Ljava/lang/Object;")?;
            if keys_equal(e, key, other)? {
                return reference(e, node, NODE, "val", "Ljava/lang/Object;");
            }
        }
        node = reference(e, node, NODE, "next", &format!("L{NODE};"))?;
    }
    Ok(0)
}

fn spread(hash: u32) -> u32 {
    (hash ^ (hash >> 16)) & 0x7fff_ffff
}
fn key_hash(e: &mut Engine, key: u64) -> Result<u32, Error> {
    if strings::is_string(e, key) {
        strings::hash_code(e, key)
    } else if e
        .java_instances
        .values
        .get(&key)
        .is_some_and(|v| v.class == super::boxed::INTEGER)
    {
        Ok(super::boxed::int_value(e, key)? as u32)
    } else {
        Err(unsupported("unmodeled map key hashCode"))
    }
}
fn keys_equal(e: &mut Engine, key: u64, other: u64) -> Result<bool, Error> {
    key_hash(e, key)?;
    key_hash(e, other)?;
    if key == other {
        return Ok(true);
    }
    match (strings::is_string(e, key), strings::is_string(e, other)) {
        (true, true) => Ok(strings::contents(e, key)? == strings::contents(e, other)?),
        (false, false) => {
            Ok(super::boxed::int_value(e, key)? == super::boxed::int_value(e, other)?)
        }
        _ => Ok(false),
    }
}
pub(super) fn put(e: &mut Engine, receiver: u64, key: u64, value: u64) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|v| v.class == MAP && v.construction == Construction::Complete)
    {
        return Err(unsupported("expected constructed ConcurrentHashMap"));
    }
    if key == 0 || value == 0 {
        return Err(Error::UncaughtJavaException {
            object: constructors::throwable::throw_null(e)?,
        });
    }
    startup::change_ordinary(e, receiver, key, Some(value))
}
