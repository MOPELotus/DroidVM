//! Android 16 libcore UUID. Only the modeled sdk signatures are JNI-visible.
use crate::{
    java::{
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct_on, throwable},
        instances::Construction,
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;
pub(in crate::java) const OWNER: &str = "java/util/UUID";
const SDK: &[(&str, &str, u32)] = &[
    ("<init>", "(JJ)V", 1),
    ("randomUUID", "()Ljava/util/UUID;", 9),
    ("fromString", "(Ljava/lang/String;)Ljava/util/UUID;", 9),
    ("toString", "()Ljava/lang/String;", 1),
    ("getMostSignificantBits", "()J", 1),
    ("getLeastSignificantBits", "()J", 1),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { SDK } else { &[] })
        .iter()
        .map(|&(n, d, f)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: f,
            code: None,
        })
}
fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid UUID declaration or invocation".into())
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if owner != OWNER {
        return Ok(false);
    }
    let flags = if is_static { 9 } else { 1 };
    if !SDK.contains(&(name, desc, flags)) {
        return Ok(false);
    }
    let c = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !c.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}
fn create(e: &mut Engine, receiver: Option<u64>, bits: u128) -> Result<u64, Error> {
    construct_on(e, &[OWNER], receiver, |e, id, _| {
        assign(
            e,
            id,
            OWNER,
            "mostSigBits",
            "J",
            Value::Long((bits >> 64) as i64),
        )?;
        assign(e, id, OWNER, "leastSigBits", "J", Value::Long(bits as i64))
    })
}
pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    use Register::Word;
    let [Word(most_low), Word(most_high), Word(least_low), Word(least_high)] = *args else {
        return Err(invalid());
    };
    create(
        e,
        receiver,
        (u128::from(most_high) << 96)
            | (u128::from(most_low) << 64)
            | (u128::from(least_high) << 32)
            | u128::from(least_low),
    )
}
fn parse(units: &[u16]) -> Option<u128> {
    if units.len() != 36 {
        return None;
    }
    let mut bits = 0;
    for (i, &unit) in units.iter().enumerate() {
        let ch = char::from_u32(unit.into())?;
        if matches!(i, 8 | 13 | 18 | 23) {
            if ch != '-' {
                return None;
            }
        } else {
            bits = (bits << 4) | u128::from(ch.to_digit(16)?);
        }
    }
    Some(bits)
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let bits = match (name, args) {
        ("randomUUID", []) => {
            let mut bytes = [0; 16];
            getrandom::getrandom(&mut bytes)
                .map_err(|err| Error::GuestAbort(format!("OS entropy unavailable: {err}")))?;
            bytes[6] = (bytes[6] & 15) | 0x40;
            bytes[8] = (bytes[8] & 63) | 0x80;
            u128::from_be_bytes(bytes)
        }
        ("fromString", [Register::Reference(0)]) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::throw_null(e)?,
            })
        }
        ("fromString", [Register::Reference(id)]) => {
            let Some(bits) = parse(&crate::strings::contents(e, *id)?) else {
                return Err(Error::UncaughtJavaException {
                    object: throwable::argument_with_message(e, "Invalid UUID string")?,
                });
            };
            bits
        }
        _ => return Err(invalid()),
    };
    create(e, None, bits).map(Returned::Reference)
}
pub(in crate::java) fn instance(e: &mut Engine, id: u64, name: &str) -> Result<Returned, Error> {
    let v = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == OWNER && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let read = |field: &str| match v.fields.get(&(OWNER.into(), field.into(), "J".into())) {
        Some(Value::Long(n)) => Ok(*n as u64),
        _ => Err(invalid()),
    };
    let hi = read("mostSigBits")?;
    let lo = read("leastSigBits")?;
    match name {
        "getMostSignificantBits" => Ok(Returned::Wide(hi)),
        "getLeastSignificantBits" => Ok(Returned::Wide(lo)),
        "toString" => e
            .new_string(&format!(
                "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                hi >> 32,
                (hi >> 16) as u16,
                hi as u16,
                lo >> 48,
                lo & 0xffff_ffff_ffff
            ))
            .map(Returned::Reference),
        _ => Err(invalid()),
    }
}
