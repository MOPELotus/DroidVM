//! Android 16 Intent.getExtras returns a shallow copy. Typed extras share
//! the ordinary materialized Bundle map, including key replacement semantics.
use super::{
    array_map, invalid, materialized_map, string, type_warning, Engine, Error, MemberReference,
    Register, Returned, BASE, OWNER,
};
use crate::java::{
    assignability,
    bootstrap::boolean,
    boxed,
    fields::{self, Operand},
};
pub(super) const INTENT: &str = "android/content/Intent";

pub(super) fn methods(owner: &str) -> &'static [(&'static str, &'static str)] {
    match owner {
        INTENT => &[
            ("getExtras", "()Landroid/os/Bundle;"),
            (
                "putExtra",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            ),
            ("getStringExtra", "(Ljava/lang/String;)Ljava/lang/String;"),
            ("putExtra", "(Ljava/lang/String;I)Landroid/content/Intent;"),
            ("getIntExtra", "(Ljava/lang/String;I)I"),
            ("putExtra", "(Ljava/lang/String;J)Landroid/content/Intent;"),
            ("getLongExtra", "(Ljava/lang/String;J)J"),
            ("putExtra", "(Ljava/lang/String;Z)Landroid/content/Intent;"),
            ("getBooleanExtra", "(Ljava/lang/String;Z)Z"),
            ("putExtra", "(Ljava/lang/String;[B)Landroid/content/Intent;"),
            ("getByteArrayExtra", "(Ljava/lang/String;)[B"),
            (
                "putExtra",
                "(Ljava/lang/String;[Ljava/lang/String;)Landroid/content/Intent;",
            ),
            (
                "getStringArrayExtra",
                "(Ljava/lang/String;)[Ljava/lang/String;",
            ),
            ("putExtra", "(Ljava/lang/String;[I)Landroid/content/Intent;"),
            ("getIntArrayExtra", "(Ljava/lang/String;)[I"),
            ("putExtra", "(Ljava/lang/String;[J)Landroid/content/Intent;"),
            ("getLongArrayExtra", "(Ljava/lang/String;)[J"),
            ("putExtra", "(Ljava/lang/String;[Z)Landroid/content/Intent;"),
            ("getBooleanArrayExtra", "(Ljava/lang/String;)[Z"),
        ],
        BASE => &[
            ("putString", "(Ljava/lang/String;Ljava/lang/String;)V"),
            ("putInt", "(Ljava/lang/String;I)V"),
            ("putLong", "(Ljava/lang/String;J)V"),
            ("getLong", "(Ljava/lang/String;)J"),
            ("getLong", "(Ljava/lang/String;J)J"),
            ("putBoolean", "(Ljava/lang/String;Z)V"),
            ("getBoolean", "(Ljava/lang/String;)Z"),
            ("getBoolean", "(Ljava/lang/String;Z)Z"),
            ("putStringArray", "(Ljava/lang/String;[Ljava/lang/String;)V"),
            ("getStringArray", "(Ljava/lang/String;)[Ljava/lang/String;"),
            ("putIntArray", "(Ljava/lang/String;[I)V"),
            ("getIntArray", "(Ljava/lang/String;)[I"),
            ("putLongArray", "(Ljava/lang/String;[J)V"),
            ("getLongArray", "(Ljava/lang/String;)[J"),
            ("putBooleanArray", "(Ljava/lang/String;[Z)V"),
            ("getBooleanArray", "(Ljava/lang/String;)[Z"),
        ],
        OWNER => &[
            ("putByteArray", "(Ljava/lang/String;[B)V"),
            ("getByteArray", "(Ljava/lang/String;)[B"),
        ],
        _ => &[],
    }
}

fn wide(words: &[Register]) -> Result<u64, Error> {
    match words {
        [Register::Word(lo), Register::Word(hi)] => Ok(u64::from(*lo) | (u64::from(*hi) << 32)),
        _ => Err(invalid()),
    }
}

fn encode(e: &mut Engine, ty: &str, args: &[Register]) -> Result<u64, Error> {
    match (ty, args) {
        ("I", [Register::Word(v)]) => boxed::box_word(e, *v),
        ("Z", [Register::Word(v @ 0..=1)]) => boolean::value_of(e, *v != 0),
        ("J", _) => boxed::box_wide(e, wide(args)?),
        ("Ljava/lang/String;", [v]) => string(e, *v),
        (array, [Register::Word(0)]) if array.starts_with('[') => Ok(0),
        (array, [Register::Reference(v)])
            if array.starts_with('[') && assignability::reference(e, *v, array)? =>
        {
            Ok(*v)
        }
        _ => Err(invalid()),
    }
}

fn read(
    e: &mut Engine,
    key: u64,
    value: u64,
    ty: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let class = e
        .java_instances
        .values
        .get(&value)
        .map(|o| o.class.as_str());
    let (expected, default, text) = match ty {
        "I" | "Z" => {
            let v = match args {
                [] => 0,
                [Register::Word(v)] => *v,
                _ => return Err(invalid()),
            };
            if ty == "I" {
                if class == Some("java/lang/Integer") {
                    return boxed::unbox_primitive(e, value, b'I').map(Returned::Word);
                }
                ("Integer", Returned::Word(v), (v as i32).to_string())
            } else {
                if class == Some("java/lang/Boolean") {
                    return boolean::unbox(e, value).map(Returned::Word);
                }
                ("Boolean", Returned::Word(v), (v != 0).to_string())
            }
        }
        "J" => {
            let v = if args.is_empty() { 0 } else { wide(args)? };
            if class == Some("java/lang/Long") {
                return boxed::long_value(e, value).map(Returned::Wide);
            }
            ("Long", Returned::Wide(v), (v as i64).to_string())
        }
        _ if args.is_empty() => {
            if value == 0 || assignability::reference(e, value, ty)? {
                return Ok(Returned::Reference(value));
            }
            let label = match ty {
                "Ljava/lang/String;" => "String",
                "[B" => "byte[]",
                "[Ljava/lang/String;" => "String[]",
                "[I" => "int[]",
                "[J" => "long[]",
                "[Z" => "boolean[]",
                _ => return Err(invalid()),
            };
            (label, Returned::Reference(0), "<null>".into())
        }
        _ => return Err(invalid()),
    };
    if value != 0 {
        type_warning(e, key, value, expected, &text)?;
    }
    Ok(default)
}

fn extras(e: &mut Engine, id: u64, create: bool) -> Result<u64, Error> {
    let field = MemberReference {
        owner: "Landroid/content/Intent;".into(),
        name: "mExtras".into(),
        descriptor: "Landroid/os/Bundle;".into(),
    };
    let Operand::Reference(bundle) = fields::read_instance(e, INTENT, &field, 2, id)? else {
        return Err(invalid());
    };
    if bundle != 0 || !create {
        return Ok(bundle);
    }
    let bundle = e.new_empty_bundle()?;
    fields::write_instance(
        e,
        INTENT,
        "putExtra",
        &field,
        2,
        id,
        Operand::Reference(bundle),
    )?;
    Ok(bundle)
}

pub(super) fn invoke(
    e: &mut Engine,
    id: u64,
    target: &MemberReference,
    args: &[Register],
    intent: bool,
) -> Result<Returned, Error> {
    let put = target.name.starts_with("put");
    let bundle = if intent { extras(e, id, put)? } else { id };
    if target.name == "getExtras" && args.is_empty() {
        if bundle == 0 {
            return Ok(Returned::Reference(0));
        }
        let src = materialized_map(e, bundle)?;
        let copy = e.new_empty_bundle()?;
        let dest = materialized_map(e, copy)?;
        array_map::copy_into_fresh(e, dest, src)?;
        return Ok(Returned::Reference(copy));
    }
    let (first, rest) = args.split_first().ok_or_else(invalid)?;
    let key = string(e, *first)?;
    let (input, output) = target.descriptor.split_once(')').ok_or_else(invalid)?;
    if put {
        let ty = input
            .strip_prefix("(Ljava/lang/String;")
            .ok_or_else(invalid)?;
        let map = materialized_map(e, bundle)?;
        let value = encode(e, ty, rest)?;
        array_map::put_string(e, map, key, value)?;
        return Ok(if intent {
            Returned::Reference(id)
        } else {
            Returned::Void
        });
    }
    let value = if bundle == 0 {
        0
    } else {
        array_map::lookup_string(e, materialized_map(e, bundle)?, key)?
    };
    read(e, key, value, output, rest)
}
