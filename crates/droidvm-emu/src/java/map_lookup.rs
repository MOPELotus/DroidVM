//! Android 16 map access for String, Integer and Class keys and ordinary node chains.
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
// Ordinary-bin traversal cannot re-enter guest code. Only accept keys
// whose hashCode and equals can both be evaluated without guest callbacks.
enum Key {
    String(u64),
    Integer(i32),
    Class(u64),
}

fn classify(e: &mut Engine, id: u64) -> Result<Key, Error> {
    if strings::is_string(e, id) {
        Ok(Key::String(id))
    } else if e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == super::boxed::INTEGER)
    {
        super::boxed::int_value(e, id).map(Key::Integer)
    } else if super::types::is_mirror(e, id) {
        Ok(Key::Class(id))
    } else {
        Err(unsupported("unmodeled map key hashCode"))
    }
}

fn key_hash(e: &mut Engine, key: u64) -> Result<u32, Error> {
    match classify(e, key)? {
        Key::String(id) => strings::hash_code(e, id),
        Key::Integer(value) => Ok(value as u32),
        Key::Class(id) => e.class_identity_hash(id),
    }
}

fn keys_equal(e: &mut Engine, key: u64, other: u64) -> Result<bool, Error> {
    match (classify(e, key)?, classify(e, other)?) {
        (Key::String(a), Key::String(b)) => {
            Ok(a == b || strings::contents(e, a)? == strings::contents(e, b)?)
        }
        (Key::Integer(a), Key::Integer(b)) => Ok(a == b),
        (Key::Class(a), Key::Class(b)) => Ok(a == b),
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
