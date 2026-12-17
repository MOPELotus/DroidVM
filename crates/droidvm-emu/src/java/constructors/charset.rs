//! Restricted bootstrap constructor chains for the Android ICU lookup cache.
use super::{assign, class_value::construct, Value};
use crate::{Engine, Error};
const OBJECT: &str = "Ljava/lang/Object;";
const STRING: &str = "Ljava/lang/String;";

pub(in crate::java) fn node(
    e: &mut Engine,
    hash: i32,
    key: u64,
    value: u64,
    next: u64,
) -> Result<u64, Error> {
    construct(e, &["java/util/HashMap$Node"], |e, id, c| {
        assign(e, id, c, "hash", "I", Value::Int(hash))?;
        assign(e, id, c, "key", OBJECT, Value::Reference(key))?;
        assign(e, id, c, "value", OBJECT, Value::Reference(value))?;
        assign(
            e,
            id,
            c,
            "next",
            "Ljava/util/HashMap$Node;",
            Value::Reference(next),
        )
    })
}
pub(in crate::java) fn entry(e: &mut Engine, key: u64, value: u64) -> Result<u64, Error> {
    construct(
        e,
        &["java/util/AbstractMap$SimpleImmutableEntry"],
        |e, id, c| {
            assign(e, id, c, "key", OBJECT, Value::Reference(key))?;
            assign(e, id, c, "value", OBJECT, Value::Reference(value))
        },
    )
}
pub(in crate::java) fn named(e: &mut Engine, canonical: &str, aliases: u64) -> Result<u64, Error> {
    let name = e.new_string(canonical)?;
    let icu = e.new_string(canonical)?;
    construct(
        e,
        &[
            "java/nio/charset/Charset",
            "com/android/icu/charset/CharsetICU",
        ],
        |e, id, c| {
            if c == "java/nio/charset/Charset" {
                assign(e, id, c, "name", STRING, Value::Reference(name))?;
                assign(
                    e,
                    id,
                    c,
                    "aliases",
                    "[Ljava/lang/String;",
                    Value::Reference(aliases),
                )
            } else {
                assign(e, id, c, "icuCanonicalName", STRING, Value::Reference(icu))
            }
        },
    )
}
// HashSet(5) creates a HashMap whose first table will have eight slots.
pub(in crate::java) fn aliases(e: &mut Engine) -> Result<(u64, u64), Error> {
    let mut map = 0;
    let set = construct(
        e,
        &[
            "java/util/AbstractCollection",
            "java/util/AbstractSet",
            "java/util/HashSet",
        ],
        |e, id, c| {
            if c == "java/util/HashSet" {
                map = construct(
                    e,
                    &["java/util/AbstractMap", "java/util/HashMap"],
                    |e, id, c| {
                        if c == "java/util/HashMap" {
                            assign(
                                e,
                                id,
                                c,
                                "loadFactor",
                                "F",
                                Value::FloatBits(0.75_f32.to_bits()),
                            )?;
                            assign(e, id, c, "threshold", "I", Value::Int(8))?;
                        }
                        Ok(())
                    },
                )?;
                assign(
                    e,
                    id,
                    c,
                    "map",
                    "Ljava/util/HashMap;",
                    Value::Reference(map),
                )?;
            }
            Ok(())
        },
    )?;
    Ok((set, map))
}
pub(in crate::java) fn immutable(e: &mut Engine, set: u64) -> Result<u64, Error> {
    crate::java::classes::initialize_engine(e, "java/util/Collections", e.current_tid)?;
    construct(
        e,
        &[
            "java/util/Collections$UnmodifiableCollection",
            "java/util/Collections$UnmodifiableSet",
        ],
        |e, id, c| {
            if c == "java/util/Collections$UnmodifiableCollection" {
                assign(
                    e,
                    id,
                    c,
                    "c",
                    "Ljava/util/Collection;",
                    Value::Reference(set),
                )?;
            }
            Ok(())
        },
    )
}
