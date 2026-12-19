//! Android 16 Uri.java:117–149,444–457,1074–1138,1184–1211,1318,
//! 1815–1854,2046–2062,2076–2087,2150–2164,2171–2181.
use super::{class_value::store, parcelling};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const URI: &str = "android/net/Uri";
const HOLDER: &str = "android/net/Uri$NotCachedHolder";
const BASE: &str = "android/net/Uri$AbstractPart";
const PART: &str = "android/net/Uri$Part";
const PATH: &str = "android/net/Uri$PathPart";
const EMPTY: &str = "android/net/Uri$Part$EmptyPart";
const ABSTRACT: &str = "android/net/Uri$AbstractHierarchicalUri";
const HIER: &str = "android/net/Uri$HierarchicalUri";
const STRING: &str = "Ljava/lang/String;";
const PART_T: &str = "Landroid/net/Uri$Part;";
const PATH_T: &str = "Landroid/net/Uri$PathPart;";

fn reference(e: &mut Engine, owner: &str, name: &str, descriptor: &str) -> Result<u64, Error> {
    classes::initialize_engine(e, owner, e.current_tid)?;
    match e.java_methods.classes[owner]
        .fields
        .get(&(name.into(), descriptor.into()))
    {
        Some(&Value::Reference(value)) if value != 0 => Ok(value),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}"))),
    }
}

fn sentinel(e: &mut Engine) -> Result<u64, Error> {
    reference(e, HOLDER, "NOT_CACHED", STRING)
}

fn parts(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let (chain, descriptor): (&[&str], _) = if owner == PART {
        (&[BASE, PART, EMPTY], PART_T)
    } else {
        (&[BASE, PATH], PATH_T)
    };
    for name in ["NULL", "EMPTY"] {
        let value = if name == "NULL" {
            0
        } else {
            e.intern_utf16_string(&[])?
        };
        let part = construct(e, chain, |e, id, class| {
            if class == BASE {
                // AbstractPart selects the encoded representation, even for null.
                let pending = sentinel(e)?;
                assign(e, id, BASE, "encoded", STRING, Value::Reference(value))?;
                assign(e, id, BASE, "decoded", STRING, Value::Reference(pending))?;
            } else if class == EMPTY {
                assign(e, id, BASE, "decoded", STRING, Value::Reference(value))?;
            }
            Ok(())
        })?;
        store(e, owner, name, descriptor, Operand::Reference(part))?;
    }
    Ok(())
}

fn hierarchy(e: &mut Engine, id: u64) -> Result<(), Error> {
    let pending = sentinel(e)?;
    assign(e, id, ABSTRACT, "host", STRING, Value::Reference(pending))?;
    assign(e, id, ABSTRACT, "port", "I", Value::Int(-2))
}

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    match owner {
        segments::LIST => return segments::initialize(e),
        PART | PATH => return parts(e, owner),
        HOLDER => {
            let pending = e.new_string("NOT CACHED")?;
            return store(e, HOLDER, "NOT_CACHED", STRING, Operand::Reference(pending));
        }
        URI => {}
        _ => return Err(Error::InvalidJavaObject(owner.into())),
    }
    let log = e.new_string(URI.rsplit('/').next().unwrap())?;
    store(e, URI, "LOG", STRING, Operand::Reference(log))?;
    classes::initialize_engine(e, HIER, e.current_tid)?;
    let null = reference(e, PART, "NULL", PART_T)?;
    let path = reference(e, PATH, "EMPTY", PATH_T)?;
    let empty = construct(e, &[URI, ABSTRACT, HIER], |e, id, class| {
        if class == ABSTRACT {
            hierarchy(e, id)?;
        }
        if class == HIER {
            let pending = sentinel(e)?;
            assign(e, id, HIER, "uriString", STRING, Value::Reference(pending))?;
            for name in ["authority", "query", "fragment"] {
                assign(e, id, HIER, name, PART_T, Value::Reference(null))?;
            }
            // With no scheme and an empty authority generatePath returns the input.
            assign(e, id, HIER, "path", PATH_T, Value::Reference(path))?;
        }
        Ok(())
    })?;
    store(
        e,
        URI,
        "EMPTY",
        "Landroid/net/Uri;",
        Operand::Reference(empty),
    )?;
    parcelling::creator(e, URI)?;
    let digits = arrays::from_chars(
        e,
        URI,
        &"0123456789ABCDEF".encode_utf16().collect::<Vec<_>>(),
    )?;
    store(e, URI, "HEX_DIGITS", "[C", Operand::Reference(digits))
}

pub(in crate::java) mod accessors;
pub(in crate::java) mod builder;
mod codec;
mod components;
pub(in crate::java) mod list;
pub(in crate::java) use components::authority;
pub(in crate::java) mod segments;
pub(in crate::java) use segments::{path_segments, segment_at, segment_count};
mod parse;
mod render;
pub(in crate::java) use parse::{definition, invoke};
pub(in crate::java) use render::text;

#[cfg(test)]
mod tests;
