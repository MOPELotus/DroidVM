//! Android 16 `Calendar` and `GregorianCalendar`. Store pending fields on the
//! guest instance so consecutive set calls normalize only at completion.
pub(super) mod civil;
use crate::{
    clocks::GuestZone,
    java::{
        arrays,
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct, throwable},
        instances::Construction,
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;
const OWNER: &str = "java/util/Calendar";
const GREG: &str = "java/util/GregorianCalendar";
const DATE: &str = "java/util/Date";
const ZONE: &str = "Ljava/util/TimeZone;";
const METHODS: &[(&str, &str, u32)] = &[
    ("getInstance", "()Ljava/util/Calendar;", 9),
    ("getInstance", "(Ljava/util/Locale;)Ljava/util/Calendar;", 9),
    (
        "getInstance",
        "(Ljava/util/TimeZone;)Ljava/util/Calendar;",
        9,
    ),
    (
        "getInstance",
        "(Ljava/util/TimeZone;Ljava/util/Locale;)Ljava/util/Calendar;",
        9,
    ),
    ("get", "(I)I", 1),
    ("set", "(II)V", 1),
    ("set", "(III)V", 17),
    ("set", "(IIIII)V", 17),
    ("set", "(IIIIII)V", 17),
    ("getTimeInMillis", "()J", 1),
    ("setTimeInMillis", "(J)V", 1),
    ("getTime", "()Ljava/util/Date;", 17),
    ("setTime", "(Ljava/util/Date;)V", 17),
    ("clear", "()V", 17),
    ("isSet", "(I)Z", 17),
    ("isLenient", "()Z", 1),
    ("setLenient", "(Z)V", 1),
    ("getTimeZone", "()Ljava/util/TimeZone;", 1),
    ("setTimeZone", "(Ljava/util/TimeZone;)V", 1),
    ("getFirstDayOfWeek", "()I", 1),
    ("getMinimalDaysInFirstWeek", "()I", 1),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { METHODS } else { &[] })
        .iter()
        .map(|&(n, d, a)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: a,
            code: None,
        })
}
fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Calendar receiver, field or argument".into())
}
fn unsupported() -> Error {
    Error::JavaDateEnvironmentUnavailable(
        "unsupported Calendar field, locale or Gregorian date range".into(),
    )
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let Some(m) = definitions(owner)
        .find(|m| m.name == name && m.descriptor == desc && (m.access_flags & 8 != 0) == is_static)
    else {
        return Ok(false);
    };
    let c = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !c.definition.methods.iter().any(|v| {
            v.name == name
                && v.descriptor == desc
                && v.access_flags == m.access_flags
                && v.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}
fn reference(e: &mut Engine, r: Register) -> Result<u64, Error> {
    match r {
        Register::Word(0) | Register::Reference(0) => Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        }),
        Register::Reference(id) => Ok(id),
        _ => Err(invalid()),
    }
}
fn week(e: &Engine, locale: u64) -> Result<(i32, i32), Error> {
    let l = e
        .java_methods
        .classes
        .get("java/util/Locale")
        .ok_or_else(invalid)?;
    let name = super::locale::NAMES
        .into_iter()
        .find(|n| {
            l.fields.get(&((*n).into(), "Ljava/util/Locale;".into()))
                == Some(&Value::Reference(locale))
        })
        .ok_or_else(unsupported)?;
    Ok(match name {
        "FRANCE" | "GERMANY" | "ITALY" | "UK" => (2, 4),
        "SIMPLIFIED_CHINESE" => (2, 1),
        _ => (1, 1),
    })
}
pub(in crate::java) fn new(e: &mut Engine, locale: u64) -> Result<u64, Error> {
    let tz = super::time_zone::create(e, e.guest_timezone()?)?;
    create(e, locale, tz)
}
fn create(e: &mut Engine, locale: u64, tz: u64) -> Result<u64, Error> {
    let (first, min) = week(e, locale)?;
    let now = e
        .guest_clock
        .ok_or_else(|| {
            Error::JavaDateEnvironmentUnavailable("Calendar requires a guest clock".into())
        })?
        .0;
    let millis = i64::try_from(now.as_millis()).map_err(|_| unsupported())?;
    construct(e, &[OWNER, GREG], |e, id, owner| {
        if owner == GREG {
            return Ok(());
        }
        for (name, desc) in [("fields", "[I"), ("stamp", "[I"), ("isSet", "[Z")] {
            let a = arrays::allocate(e, OWNER, desc, 17)?;
            assign(e, id, OWNER, name, desc, Value::Reference(a))?;
        }
        assign(e, id, OWNER, "zone", ZONE, Value::Reference(tz))?;
        assign(e, id, OWNER, "firstDayOfWeek", "I", Value::Int(first))?;
        assign(e, id, OWNER, "minimalDaysInFirstWeek", "I", Value::Int(min))?;
        assign(e, id, OWNER, "lenient", "Z", Value::Boolean(true))?;
        set_time(e, id, millis)
    })
}
fn value(e: &Engine, id: u64, name: &str, desc: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.class == GREG
                && (v.construction == Construction::Complete
                    || v.construction == Construction::Running(e.current_tid))
        })
        .and_then(|v| v.fields.get(&(OWNER.into(), name.into(), desc.into())))
        .cloned()
        .ok_or_else(invalid)
}
fn object(e: &Engine, id: u64, name: &str, desc: &str) -> Result<u64, Error> {
    match value(e, id, name, desc)? {
        Value::Reference(r) if r != 0 => Ok(r),
        _ => Err(invalid()),
    }
}
fn integer(e: &Engine, id: u64, name: &str) -> Result<i32, Error> {
    match value(e, id, name, "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(invalid()),
    }
}
pub(in crate::java) fn zone(e: &Engine, id: u64) -> Result<GuestZone, Error> {
    super::time_zone::zone(e, object(e, id, "zone", ZONE)?)
}
fn read(e: &Engine, id: u64, name: &str) -> Result<[i32; 17], Error> {
    let mut result = [0; 17];
    let data = arrays::primitive_bytes(e, object(e, id, name, "[I")?)?;
    if data.len() != 68 {
        return Err(invalid());
    }
    for (slot, bytes) in result.iter_mut().zip(data.chunks_exact(4)) {
        *slot = i32::from_le_bytes(bytes.try_into().unwrap());
    }
    Ok(result)
}
fn store(
    e: &mut Engine,
    id: u64,
    fields: &[i32; 17],
    stamps: &[i32; 17],
    computed: bool,
) -> Result<(), Error> {
    let values = object(e, id, "fields", "[I")?;
    let stamp = object(e, id, "stamp", "[I")?;
    let present = object(e, id, "isSet", "[Z")?;
    for i in 0..17 {
        arrays::put_element(e, values, i as i32, "[I", &fields[i].to_le_bytes())?;
        arrays::put_element(e, stamp, i as i32, "[I", &stamps[i].to_le_bytes())?;
        arrays::put_element(e, present, i as i32, "[Z", &[u8::from(stamps[i] != 0)])?;
    }
    for name in ["isTimeSet", "areFieldsSet"] {
        assign(e, id, OWNER, name, "Z", Value::Boolean(computed))?;
    }
    Ok(())
}
pub(in crate::java) fn set_time(e: &mut Engine, id: u64, millis: i64) -> Result<(), Error> {
    let f = civil::fields(
        millis,
        zone(e, id)?,
        integer(e, id, "firstDayOfWeek")?,
        integer(e, id, "minimalDaysInFirstWeek")?,
    )?;
    store(e, id, &f, &[1; 17], true)?;
    assign(e, id, OWNER, "time", "J", Value::Long(millis))
}
fn complete(e: &mut Engine, id: u64) -> Result<i64, Error> {
    if value(e, id, "isTimeSet", "Z")? == Value::Boolean(true) {
        return match value(e, id, "time", "J")? {
            Value::Long(v) => Ok(v),
            _ => Err(invalid()),
        };
    }
    let f = read(e, id, "fields")?;
    let s = read(e, id, "stamp")?;
    let Some(millis) = civil::instant(
        &f,
        &s,
        zone(e, id)?,
        value(e, id, "lenient", "Z")? == Value::Boolean(true),
    )?
    else {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_without_message(e)?,
        });
    };
    set_time(e, id, millis)?;
    Ok(millis)
}
fn set(e: &mut Engine, id: u64, args: &[Register]) -> Result<Returned, Error> {
    let mut fields = read(e, id, "fields")?;
    let mut stamps = read(e, id, "stamp")?;
    let mut next = (*stamps.iter().max().unwrap()).max(1);
    let indices = &[1usize, 2, 5, 11, 12, 13];
    let (keys, values): (&[usize], &[Register]) = match args {
        [Register::Word(index), register] => (&[*index as usize], std::slice::from_ref(register)),
        _ if matches!(args.len(), 3 | 5 | 6) => (&indices[..args.len()], args),
        _ => return Err(invalid()),
    };
    for (&index, register) in keys.iter().zip(values) {
        if !matches!(index, 1 | 2 | 5 | 6 | 9..=14) {
            return Err(unsupported());
        }
        let Register::Word(word) = register else {
            return Err(invalid());
        };
        fields[index] = *word as i32;
        next = next.checked_add(1).ok_or_else(unsupported)?;
        stamps[index] = next;
    }
    store(e, id, &fields, &stamps, false)?;
    Ok(Returned::Void)
}
fn date(e: &mut Engine, id: u64) -> Result<Returned, Error> {
    let t = complete(e, id)?;
    let date = construct(e, &[DATE], |e, id, _| {
        assign(e, id, DATE, "fastTime", "J", Value::Long(t))
    })?;
    Ok(Returned::Reference(date))
}
fn factory(e: &mut Engine, desc: &str, args: &[Register]) -> Result<u64, Error> {
    match args {
        [] => {
            let l = e.java_format_locale()?;
            new(e, l)
        }
        [arg] if desc.starts_with("(Ljava/util/Locale;") => {
            let l = reference(e, *arg)?;
            new(e, l)
        }
        [z] => {
            let zone = reference(e, *z)?;
            let l = e.java_format_locale()?;
            create(e, l, zone)
        }
        [z, l] => {
            let zone = reference(e, *z)?;
            let locale = reference(e, *l)?;
            create(e, locale, zone)
        }
        _ => Err(invalid()),
    }
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::Word;
    let Some(id) = receiver else {
        if name != "getInstance" {
            return Err(invalid());
        }
        let result = factory(e, desc, args)?;
        return Ok(Returned::Reference(result));
    };
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == GREG && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    match (name, args) {
        ("get", [Word(k)]) if *k < 17 => {
            complete(e, id)?;
            return Ok(Returned::Word(read(e, id, "fields")?[*k as usize] as u32));
        }
        ("set", args) => return set(e, id, args),
        ("clear", []) => store(e, id, &[0; 17], &[0; 17], false)?,
        ("isSet", [Word(k)]) if *k < 17 => {
            return Ok(Returned::Word(u32::from(
                read(e, id, "stamp")?[*k as usize] != 0,
            )))
        }
        ("getTimeInMillis", []) => return Ok(Returned::Wide(complete(e, id)? as u64)),
        ("setTimeInMillis", [Word(lo), Word(hi)]) => {
            set_time(e, id, (u64::from(*lo) | (u64::from(*hi) << 32)) as i64)?;
        }
        ("getTime", []) => return date(e, id),
        ("setTime", [r]) => {
            let date = reference(e, *r)?;
            let Some(Value::Long(v)) = e
                .java_instances
                .values
                .get(&date)
                .filter(|v| v.class == DATE && v.construction == Construction::Complete)
                .and_then(|v| v.fields.get(&(DATE.into(), "fastTime".into(), "J".into())))
            else {
                return Err(invalid());
            };
            set_time(e, id, *v)?;
        }
        ("getTimeZone", []) => return Ok(Returned::Reference(object(e, id, "zone", ZONE)?)),
        ("setTimeZone", [arg]) => {
            let tz = reference(e, *arg)?;
            super::time_zone::zone(e, tz)?;
            let ready = value(e, id, "isTimeSet", "Z")? == Value::Boolean(true);
            let old = object(e, id, "zone", ZONE)?;
            assign(e, id, OWNER, "zone", ZONE, Value::Reference(tz))?;
            if ready {
                let millis = complete(e, id)?;
                if let Err(err) = set_time(e, id, millis) {
                    assign(e, id, OWNER, "zone", ZONE, Value::Reference(old))?;
                    return Err(err);
                }
            }
        }
        ("isLenient", []) => {
            return Ok(Returned::Word(u32::from(
                value(e, id, "lenient", "Z")? == Value::Boolean(true),
            )))
        }
        ("setLenient", [Word(v)]) => assign(e, id, OWNER, "lenient", "Z", Value::Boolean(*v != 0))?,
        ("getFirstDayOfWeek", []) => {
            return Ok(Returned::Word(integer(e, id, "firstDayOfWeek")? as u32))
        }
        ("getMinimalDaysInFirstWeek", []) => {
            return Ok(Returned::Word(
                integer(e, id, "minimalDaysInFirstWeek")? as u32
            ))
        }
        _ => return Err(invalid()),
    }
    Ok(Returned::Void)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn calendar(locale: &str) -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        e.configure_clock(Duration::from_secs(123), Duration::ZERO)
            .unwrap();
        e.configure_java_format_locale(locale).unwrap();
        e.configure_guest_named_timezone("America/New_York")
            .unwrap();
        let Returned::Reference(id) =
            invoke(&mut e, None, "getInstance", "()Ljava/util/Calendar;", &[]).unwrap()
        else {
            panic!()
        };
        (e, id)
    }

    #[test]
    fn spring_gap_week_number_and_date_round_trip() {
        // JDK Calendar, America/New_York, 2024-03-10 02:30 (nonexistent).
        for (locale, week, month_week) in [("US", 11, 3), ("UK", 10, 1), ("CHINA", 10, 2)] {
            let (mut e, id) = calendar(locale);
            assert_eq!(complete(&mut e, id).unwrap(), 123_000);
            invoke(&mut e, Some(id), "clear", "()V", &[]).unwrap();
            let args = [2024, 2, 10, 2, 30, 0].map(Register::Word);
            invoke(&mut e, Some(id), "set", "(IIIIII)V", &args).unwrap();
            assert_eq!(complete(&mut e, id).unwrap(), 1_710_055_800_000);
            assert_eq!(
                read(&e, id, "fields").unwrap(),
                [
                    1,
                    2024,
                    2,
                    week,
                    month_week,
                    10,
                    70,
                    1,
                    2,
                    0,
                    3,
                    3,
                    30,
                    0,
                    0,
                    -18_000_000,
                    3_600_000
                ]
            );
            let Returned::Reference(d) =
                invoke(&mut e, Some(id), "getTime", "()Ljava/util/Date;", &[]).unwrap()
            else {
                panic!()
            };
            set_time(&mut e, id, -1).unwrap();
            assert_eq!(read(&e, id, "fields").unwrap()[14], 999);
            invoke(
                &mut e,
                Some(id),
                "setTime",
                "(Ljava/util/Date;)V",
                &[Register::Reference(d)],
            )
            .unwrap();
            assert_eq!(complete(&mut e, id).unwrap(), 1_710_055_800_000);
        }
    }
    #[test]
    fn strict_validation_waits_for_time_conversion() {
        let (mut e, id) = calendar("US");
        invoke(&mut e, Some(id), "clear", "()V", &[]).unwrap();
        invoke(&mut e, Some(id), "setLenient", "(Z)V", &[Register::Word(0)]).unwrap();
        set(&mut e, id, &[2024, 1, 30, 23, 59, 59].map(Register::Word)).unwrap();
        assert!(matches!(
            complete(&mut e, id),
            Err(Error::UncaughtJavaException { .. })
        ));
        set(&mut e, id, &[5, 29].map(Register::Word)).unwrap();
        assert_eq!(complete(&mut e, id).unwrap(), 1_709_269_199_000);
    }
}
