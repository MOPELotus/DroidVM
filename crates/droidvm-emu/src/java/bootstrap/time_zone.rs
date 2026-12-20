//! Android 16 `TimeZone.java` 616–640,691–732 and `ZoneInfo.getOffset(long)`.
//! Named zones use the ID as an immutable key into the bundled rules.
use crate::clocks::GuestZone;
use crate::java::{
    bytecode::{Register, Returned},
    constructors::{assign, class_value::construct, throwable},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const BASE: &str = "java/util/TimeZone";
const SIMPLE: &str = "java/util/SimpleTimeZone";
const ZONE: &str = "libcore/util/ZoneInfo";
const STRING: &str = "Ljava/lang/String;";
const SDK: &[(&str, &str, u32)] = &[
    ("getDefault", "()Ljava/util/TimeZone;", 9),
    ("getTimeZone", "(Ljava/lang/String;)Ljava/util/TimeZone;", 9),
    ("getID", "()Ljava/lang/String;", 1),
    ("getOffset", "(J)I", 1),
    ("getRawOffset", "()I", 1),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let base = owner == BASE;
    let concrete = matches!(owner, SIMPLE | ZONE);
    SDK.iter()
        .filter(move |&&(name, _, _)| {
            base || (concrete && matches!(name, "getOffset" | "getRawOffset"))
        })
        .map(|&(name, desc, flags)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags: flags,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid TimeZone object or invocation".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let flags = if is_static { 9 } else { 1 };
    if !matches!(owner, BASE | SIMPLE | ZONE)
        || !SDK.contains(&(name, desc, flags))
        || (owner != BASE && !matches!(name, "getOffset" | "getRawOffset"))
    {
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

fn label(sign: char, seconds: u32) -> String {
    let mut id = format!("GMT{sign}{:02}:{:02}", seconds / 3600, seconds / 60 % 60);
    if seconds % 60 != 0 {
        use std::fmt::Write;
        write!(id, ":{:02}", seconds % 60).unwrap();
    }
    id
}

fn custom(text: &str) -> Option<(String, GuestZone)> {
    let body = text.strip_prefix("GMT")?;
    let sign = body.chars().next()?;
    if !matches!(sign, '+' | '-') {
        return None;
    }
    let tail = &body[1..];
    if !tail.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return None;
    }
    let number = |n: &str| n.parse::<u32>().ok();
    let (h, m, s) = match tail.split(':').collect::<Vec<_>>().as_slice() {
        [h] if h.len() <= 2 => (number(h)?, 0, 0),
        [hhmm] if hhmm.len() <= 4 => {
            let (h, m) = hhmm.split_at(hhmm.len() - 2);
            (number(h)?, number(m)?, 0)
        }
        [h, m] if h.len() <= 2 && m.len() == 2 => (number(h)?, number(m)?, 0),
        [h, m, s] if h.len() <= 2 && m.len() == 2 && s.len() == 2 => {
            (number(h)?, number(m)?, number(s)?)
        }
        _ => return None,
    };
    if h > 23 || m > 59 || s > 59 {
        return None;
    }
    let seconds = h * 3600 + m * 60 + s;
    Some((
        label(sign, seconds),
        GuestZone::Fixed(if sign == '-' {
            -(seconds as i32)
        } else {
            seconds as i32
        }),
    ))
}

fn parse(text: &str) -> (String, GuestZone) {
    match text {
        "GMT" | "UTC" => (text.into(), GuestZone::Fixed(0)),
        _ if text.len() > 255 => ("GMT".into(), GuestZone::Fixed(0)),
        _ => text
            .parse()
            .ok()
            .map(|tz| (text.into(), GuestZone::Named(tz)))
            .or_else(|| custom(text))
            .unwrap_or_else(|| ("GMT".into(), GuestZone::Fixed(0))),
    }
}

fn build(e: &mut Engine, text: &str, rules: GuestZone) -> Result<u64, Error> {
    let name = e.new_string(text)?;
    let owner = if matches!(rules, GuestZone::Fixed(_)) {
        SIMPLE
    } else {
        ZONE
    };
    construct(e, &[BASE, owner], |e, id, c| {
        if c == BASE {
            return assign(e, id, c, "ID", STRING, Value::Reference(name));
        }
        if let GuestZone::Fixed(seconds) = rules {
            assign(e, id, c, "rawOffset", "I", Value::Int(seconds * 1000))?;
        }
        Ok(())
    })
}

pub(in crate::java) fn create(e: &mut Engine, rules: GuestZone) -> Result<u64, Error> {
    let name = match rules {
        GuestZone::Fixed(0) => "GMT".into(),
        GuestZone::Fixed(s) => label(if s < 0 { '-' } else { '+' }, s.unsigned_abs()),
        GuestZone::Named(tz) => tz.name().into(),
    };
    build(e, &name, rules)
}

fn identity(e: &Engine, id: u64) -> Result<u64, Error> {
    let o = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    if !matches!(o.class.as_str(), SIMPLE | ZONE) || o.construction != Construction::Complete {
        return Err(invalid());
    }
    match o.fields.get(&(BASE.into(), "ID".into(), STRING.into())) {
        Some(Value::Reference(name)) if *name != 0 => Ok(*name),
        _ => Err(invalid()),
    }
}

pub(in crate::java) fn zone(e: &Engine, id: u64) -> Result<GuestZone, Error> {
    let name = identity(e, id)?;
    let o = &e.java_instances.values[&id];
    if o.class == SIMPLE {
        return match o
            .fields
            .get(&(SIMPLE.into(), "rawOffset".into(), "I".into()))
        {
            Some(Value::Int(ms)) if ms % 1000 == 0 => Ok(GuestZone::Fixed(ms / 1000)),
            _ => Err(invalid()),
        };
    }
    String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid())?
        .parse()
        .map(GuestZone::Named)
        .map_err(|_| invalid())
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if !SDK.contains(&(name, desc, if receiver.is_none() { 9 } else { 1 })) {
        return Err(invalid());
    }
    Ok(match (receiver, name, args) {
        (None, "getDefault", []) => Returned::Reference(create(e, e.guest_timezone()?)?),
        (None, "getTimeZone", [Register::Reference(0)]) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::throw_null(e)?,
            })
        }
        (None, "getTimeZone", [Register::Reference(input)]) => {
            let (label, rules) = parse(&String::from_utf16_lossy(&crate::strings::contents(
                e, *input,
            )?));
            Returned::Reference(build(e, &label, rules)?)
        }
        (Some(id), "getID", []) => Returned::Reference(identity(e, id)?),
        (Some(id), "getOffset", [Register::Word(lo), Register::Word(hi)]) => {
            let millis = (i64::from(*hi) << 32) | i64::from(*lo);
            Returned::Word((zone(e, id)?.offset(millis.div_euclid(1000))? * 1000) as u32)
        }
        (Some(id), "getRawOffset", []) => {
            let raw = match zone(e, id)? {
                GuestZone::Fixed(s) => s,
                z @ GuestZone::Named(_) => {
                    let (time, _) = e.guest_clock.ok_or_else(|| {
                        Error::JavaDateEnvironmentUnavailable(
                            "named raw offset requires guest clock".into(),
                        )
                    })?;
                    z.offsets(time.as_secs() as i64)?.0
                }
            };
            Returned::Word((raw * 1000) as u32)
        }
        _ => return Err(invalid()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_custom_zones_and_unknown_fallback() {
        for (input, id, seconds) in [
            ("UTC", "UTC", 0),
            ("GMT-8", "GMT-08:00", -28800),
            ("GMT+545", "GMT+05:45", 20700),
            ("GMT-00:00:01", "GMT-00:00:01", -1),
            ("GMT-00", "GMT-00:00", 0),
            ("GMT+24:00", "GMT", 0),
            ("GMT+", "GMT", 0),
            ("No/SuchZone", "GMT", 0),
        ] {
            assert_eq!(parse(input), (id.to_owned(), GuestZone::Fixed(seconds)));
        }
    }

    #[test]
    fn zone_reference_is_a_snapshot_and_uses_the_requested_instant() {
        let mut e = Engine::new().unwrap();
        e.configure_guest_named_timezone("America/New_York")
            .unwrap();
        let Returned::Reference(id) =
            invoke(&mut e, None, "getDefault", "()Ljava/util/TimeZone;", &[]).unwrap()
        else {
            panic!()
        };
        e.configure_guest_fixed_timezone(0).unwrap();
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, identity(&e, id).unwrap()).unwrap())
                .unwrap(),
            "America/New_York"
        );
        for (ms, offset) in [
            (1_710_053_999_000_i64, -18_000_000_i32),
            (1_710_054_000_000, -14_400_000),
        ] {
            let args = [Register::Word(ms as u32), Register::Word((ms >> 32) as u32)];
            assert_eq!(
                invoke(&mut e, Some(id), "getOffset", "(J)I", &args).unwrap(),
                Returned::Word(offset as u32)
            );
        }
        let input = e.new_string("GMT+545").unwrap();
        let Returned::Reference(fixed) = invoke(
            &mut e,
            None,
            "getTimeZone",
            "(Ljava/lang/String;)Ljava/util/TimeZone;",
            &[Register::Reference(input)],
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(zone(&e, fixed).unwrap(), GuestZone::Fixed(20700));
    }
}
