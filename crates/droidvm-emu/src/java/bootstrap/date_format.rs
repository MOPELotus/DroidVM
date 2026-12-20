mod data;
mod parse;
mod pattern;
mod symbols;
const SYMBOLS: &str = "java/text/DateFormatSymbols";
const PARSE_ERROR: &str = "java/text/ParseException";
const SYMBOL_ARRAY: &str = "[Ljava/lang/String;";
const GET_STRINGS: &str = "()[Ljava/lang/String;";
const FORMAT_DATE: &str = "(Ljava/util/Date;)Ljava/lang/String;";
const PARSE_DATE: &str = "(Ljava/lang/String;)Ljava/util/Date;";
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    constructors::{assign, class_value::construct_on, throwable},
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;
pub(in crate::java) const OWNER: &str = "java/text/SimpleDateFormat";
const FORMAT: &str = "java/text/Format";
const BASE: &str = "java/text/DateFormat";
const DATE: &str = "java/util/Date";
const ONE: &str = "(Ljava/lang/String;)V";
const TWO: &str = "(Ljava/lang/String;Ljava/util/Locale;)V";
fn invalid() -> Error {
    Error::InvalidJavaObject("invalid date constructor or receiver".into())
}
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let entries: &[(&str, &str, u32)] = match owner {
        OWNER => &[
            ("<init>", ONE, 1),
            ("<init>", TWO, 1),
            ("getDateFormatSymbols", "()Ljava/text/DateFormatSymbols;", 1),
            ("toPattern", "()Ljava/lang/String;", 1),
            ("applyPattern", ONE, 1),
        ],
        "java/util/Locale" => &[(
            "getDefault",
            "(Ljava/util/Locale$Category;)Ljava/util/Locale;",
            9,
        )],
        FORMAT => &[
            ("<init>", "()V", 4),
            ("format", "(Ljava/lang/Object;)Ljava/lang/String;", 17),
        ],
        BASE => &[
            ("<init>", "()V", 4),
            ("format", FORMAT_DATE, 17),
            ("parse", PARSE_DATE, 1),
            ("setTimeZone", "(Ljava/util/TimeZone;)V", 1),
            ("getTimeZone", "()Ljava/util/TimeZone;", 1),
            ("setLenient", "(Z)V", 1),
            ("isLenient", "()Z", 1),
            ("getCalendar", "()Ljava/util/Calendar;", 1),
            ("getNumberFormat", "()Ljava/text/NumberFormat;", 1),
        ],
        SYMBOLS => &[
            ("<init>", "()V", 1),
            ("<init>", "(Ljava/util/Locale;)V", 1),
            ("getInstance", "()Ljava/text/DateFormatSymbols;", 25),
            (
                "getInstance",
                "(Ljava/util/Locale;)Ljava/text/DateFormatSymbols;",
                25,
            ),
            ("getMonths", GET_STRINGS, 1),
            ("getShortMonths", GET_STRINGS, 1),
            ("getWeekdays", GET_STRINGS, 1),
            ("getShortWeekdays", GET_STRINGS, 1),
            ("getEras", GET_STRINGS, 1),
            ("getAmPmStrings", GET_STRINGS, 1),
        ],
        PARSE_ERROR => &[("getErrorOffset", "()I", 1)],
        DATE => &[
            ("<init>", "(J)V", 1),
            ("<init>", "()V", 1),
            ("getTime", "()J", 1),
        ],
        _ => &[],
    };
    entries.iter().map(|&(n, d, a)| Method {
        name: n.into(),
        descriptor: d.into(),
        access_flags: a,
        code: None,
    })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    let owner = match (owner, name, desc) {
        (OWNER | BASE, "format", "(Ljava/lang/Object;)Ljava/lang/String;") => FORMAT,
        (OWNER, n, _)
            if n != "<init>"
                && definitions(BASE).any(|m| m.name == name && m.descriptor == desc) =>
        {
            BASE
        }
        _ => owner,
    };
    let Some(m) = definitions(owner).find(|m| m.name == name && m.descriptor == desc) else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|v| {
                v.name == m.name
                    && v.descriptor == m.descriptor
                    && v.access_flags == m.access_flags
                    && v.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}
fn reference(r: &Register) -> Result<u64, Error> {
    match r {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(invalid()),
    }
}
fn nonnull(e: &mut Engine, id: u64) -> Result<(), Error> {
    if id == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, "pattern or locale == null")?,
        });
    }
    Ok(())
}
fn compiled(e: &mut Engine, pattern: u64) -> Result<u64, Error> {
    nonnull(e, pattern)?;
    let units = strings::contents(e, pattern)?;
    let data = match crate::date_pattern::compile(&units) {
        Ok(v) => v,
        Err(err) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, &format!("{err:?}"))?,
            })
        }
    };
    arrays::from_chars(e, OWNER, &data)
}
pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    owner: &str,
    desc: &str,
    args: &[Register],
) -> Result<u64, Error> {
    if owner == SYMBOLS {
        return symbols::create(e, receiver, args);
    }
    if owner == DATE {
        if desc == "()V" && args.is_empty() {
            let now = e
                .guest_clock
                .ok_or_else(|| {
                    Error::JavaDateEnvironmentUnavailable("Date() requires clock".into())
                })?
                .0
                .as_millis();
            let time = i64::try_from(now).map_err(|_| invalid())?;
            return date(e, receiver, time);
        }
        let ("(J)V", [Register::Word(lo), Register::Word(hi)]) = (desc, args) else {
            return Err(invalid());
        };
        let time = (u64::from(*lo) | (u64::from(*hi) << 32)) as i64;
        return date(e, receiver, time);
    }
    if owner == FORMAT || owner == BASE {
        if desc != "()V" || !args.is_empty() {
            return Err(invalid());
        }
        let chain = if owner == FORMAT {
            vec![FORMAT]
        } else {
            vec![FORMAT, BASE]
        };
        return construct_on(e, &chain, receiver, |_, _, _| Ok(()));
    }
    if owner != OWNER {
        return Err(invalid());
    }
    let (pattern, locale) = match (desc, args) {
        (ONE, [p]) => {
            let locale = e.java_format_locale()?;
            return constructor(e, receiver, owner, TWO, &[*p, Register::Reference(locale)]);
        }
        (TWO, [p, l]) => (reference(p)?, reference(l)?),
        _ => return Err(invalid()),
    };
    initialize(e, receiver, pattern, locale)
}
fn date(e: &mut Engine, receiver: Option<u64>, time: i64) -> Result<u64, Error> {
    construct_on(e, &[DATE], receiver, |e, id, _| {
        assign(e, id, DATE, "fastTime", "J", Value::Long(time))
    })
}
fn initialize(
    e: &mut Engine,
    receiver: Option<u64>,
    pattern: u64,
    locale: u64,
) -> Result<u64, Error> {
    construct_on(e, &[FORMAT, BASE, OWNER], receiver, |e, id, owner| {
        if owner != OWNER {
            return Ok(());
        }
        nonnull(e, pattern)?;
        nonnull(e, locale)?;
        let symbols = symbols::create(e, None, &[Register::Reference(locale)])?;
        let calendar = super::calendar::new(e, locale)?;
        let numbers = super::number_format::integer(e, locale, false)?;
        assign(
            e,
            id,
            OWNER,
            "formatData",
            "Ljava/text/DateFormatSymbols;",
            Value::Reference(symbols),
        )?;
        assign(
            e,
            id,
            BASE,
            "calendar",
            "Ljava/util/Calendar;",
            Value::Reference(calendar),
        )?;
        assign(
            e,
            id,
            BASE,
            "numberFormat",
            "Ljava/text/NumberFormat;",
            Value::Reference(numbers),
        )?;
        assign(
            e,
            id,
            OWNER,
            "pattern",
            "Ljava/lang/String;",
            Value::Reference(pattern),
        )?;
        assign(
            e,
            id,
            OWNER,
            "locale",
            "Ljava/util/Locale;",
            Value::Reference(locale),
        )?;
        let code = compiled(e, pattern)?;
        assign(
            e,
            id,
            OWNER,
            "compiledPattern",
            "[C",
            Value::Reference(code),
        )?;
        let (millis, year) = e.java_gregorian_century_start()?;
        crate::java::classes::initialize_engine(e, DATE, e.current_tid)?;
        let date = construct_on(e, &[DATE], None, |e, date, _| {
            assign(e, date, DATE, "fastTime", "J", Value::Long(millis))
        })?;
        assign(
            e,
            id,
            OWNER,
            "defaultCenturyStart",
            "Ljava/util/Date;",
            Value::Reference(date),
        )?;
        assign(
            e,
            id,
            OWNER,
            "defaultCenturyStartYear",
            "I",
            Value::Int(year),
        )?;
        Ok(())
    })
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let obj = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    if obj.construction != crate::java::instances::Construction::Complete {
        return Err(invalid());
    }
    if obj.class == SYMBOLS && args.is_empty() {
        return symbols::get(e, id, name);
    }
    if obj.class == DATE && name == "getTime" && args.is_empty() {
        return Ok(Returned::Wide(time(e, id)? as u64));
    }
    if obj.class == PARSE_ERROR && name == "getErrorOffset" && args.is_empty() {
        let Value::Int(offset) = slot(e, id, PARSE_ERROR, "errorOffset", "I")? else {
            return Err(invalid());
        };
        return Ok(Returned::Word(offset as u32));
    }
    if obj.class != OWNER {
        return Err(invalid());
    }
    match (name, args) {
        ("getTimeZone" | "setTimeZone" | "setLenient" | "isLenient", _) => {
            let descriptor = definitions(BASE)
                .find(|m| m.name == name)
                .ok_or_else(invalid)?
                .descriptor;
            super::calendar::invoke(e, Some(calendar(e, id)?), name, &descriptor, args)
        }
        ("getCalendar", []) => Ok(Returned::Reference(calendar(e, id)?)),
        ("getNumberFormat", []) => Ok(Returned::Reference(link(
            e,
            id,
            BASE,
            "numberFormat",
            "Ljava/text/NumberFormat;",
        )?)),
        ("getDateFormatSymbols", []) => {
            let locale = link(e, id, OWNER, "locale", "Ljava/util/Locale;")?;
            symbols::create(e, None, &[Register::Reference(locale)]).map(Returned::Reference)
        }
        ("format", [arg]) => pattern::format(e, id, reference(arg)?),
        ("parse", [arg]) => parse::parse(e, id, reference(arg)?),
        ("toPattern", []) => {
            let Value::Reference(p) =
                obj.fields[&(OWNER.into(), "pattern".into(), "Ljava/lang/String;".into())]
            else {
                return Err(invalid());
            };
            Ok(Returned::Reference(p))
        }
        ("applyPattern", [p]) => {
            let p = reference(p)?;
            let code = compiled(e, p)?;
            assign(
                e,
                id,
                OWNER,
                "compiledPattern",
                "[C",
                Value::Reference(code),
            )?;
            assign(
                e,
                id,
                OWNER,
                "pattern",
                "Ljava/lang/String;",
                Value::Reference(p),
            )?;
            Ok(Returned::Void)
        }
        _ => Err(invalid()),
    }
}

pub(in crate::java) fn initialize_category(e: &mut Engine) -> Result<(), Error> {
    const C: &str = "java/util/Locale$Category";
    for (ordinal, name) in [(0, "DISPLAY"), (1, "FORMAT")] {
        let id = construct_on(e, &["java/lang/Enum", C], None, |e, id, owner| {
            if owner == "java/lang/Enum" {
                let text = strings::create(e, &name.encode_utf16().collect::<Vec<_>>())?;
                assign(
                    e,
                    id,
                    owner,
                    "name",
                    "Ljava/lang/String;",
                    Value::Reference(text),
                )?;
                assign(e, id, owner, "ordinal", "I", Value::Int(ordinal))?;
            }
            Ok(())
        })?;
        super::class_value::store(
            e,
            C,
            name,
            "Ljava/util/Locale$Category;",
            crate::java::fields::Operand::Reference(id),
        )?;
    }
    Ok(())
}
fn slot(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}
fn link(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match slot(e, id, owner, name, ty)? {
        Value::Reference(value) if value != 0 => Ok(value),
        _ => Err(invalid()),
    }
}
fn calendar(e: &Engine, id: u64) -> Result<u64, Error> {
    link(e, id, BASE, "calendar", "Ljava/util/Calendar;")
}
fn time(e: &Engine, id: u64) -> Result<i64, Error> {
    let Value::Long(value) = slot(e, id, DATE, "fastTime", "J")? else {
        return Err(invalid());
    };
    Ok(value)
}
pub(in crate::java) fn static_call(
    e: &mut Engine,
    class: &str,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    match (class, name) {
        ("java/util/Locale", "getDefault") => default_locale(e, args),
        (SYMBOLS, "getInstance") => symbols::create(e, None, args).map(Returned::Reference),
        _ => Err(invalid()),
    }
}
pub(in crate::java) fn default_locale(
    e: &mut Engine,
    args: &[Register],
) -> Result<Returned, Error> {
    let [arg] = args else { return Err(invalid()) };
    let id = reference(arg)?;
    nonnull(e, id)?;
    crate::java::classes::initialize_engine(e, "java/util/Locale$Category", e.current_tid)?;
    if e.java_methods.classes["java/util/Locale$Category"].fields
        [&("FORMAT".into(), "Ljava/util/Locale$Category;".into())]
        != Value::Reference(id)
    {
        return Err(Error::JavaDateEnvironmentUnavailable(
            "DISPLAY default Locale is not implemented".into(),
        ));
    }
    e.java_format_locale().map(Returned::Reference)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn engine() -> Engine {
        let mut e = Engine::new().unwrap();
        e.configure_java_format_locale("US").unwrap();
        e.configure_guest_fixed_timezone(0).unwrap();
        e.configure_clock(Duration::from_secs(951_825_600), Duration::ZERO)
            .unwrap();
        crate::java::classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        e
    }
    fn make(e: &mut Engine, p: &str) -> u64 {
        let p = strings::create(e, &p.encode_utf16().collect::<Vec<_>>()).unwrap();
        constructor(e, None, OWNER, ONE, &[Register::Reference(p)]).unwrap()
    }
    #[test]
    fn date_symbols_are_copied_and_format_parse_round_trip() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(Duration::from_secs(951_825_600), Duration::ZERO)
            .unwrap();
        e.configure_guest_fixed_timezone(19800).unwrap();
        e.configure_java_format_locale("US").unwrap();
        let id = make(&mut e, "EEE, dd MMM yyyy HH:mm:ss.SSS XXX");
        let Returned::Reference(symbols) = invoke(&mut e, id, "getDateFormatSymbols", &[]).unwrap()
        else {
            panic!()
        };
        let Returned::Reference(first_months) = invoke(&mut e, symbols, "getMonths", &[]).unwrap()
        else {
            panic!()
        };
        arrays::put_reference(&mut e, first_months, 0, 0).unwrap();
        let Returned::Reference(second_months) = invoke(&mut e, symbols, "getMonths", &[]).unwrap()
        else {
            panic!()
        };
        assert_ne!(arrays::get_reference(&e, second_months, 0).unwrap(), 0);
        // OpenJDK 21 Locale.US, GMT+05:30.
        for (ms, expected) in [
            (-1, "Thu, 01 Jan 1970 05:29:59.999 +05:30"),
            (951_825_600_123, "Tue, 29 Feb 2000 17:30:00.123 +05:30"),
        ] {
            let d = date(&mut e, None, ms).unwrap();
            let Returned::Reference(s) =
                invoke(&mut e, id, "format", &[Register::Reference(d)]).unwrap()
            else {
                panic!()
            };
            assert_eq!(
                String::from_utf16(&strings::contents(&e, s).unwrap()).unwrap(),
                expected
            );
            let Returned::Reference(parsed) =
                invoke(&mut e, id, "parse", &[Register::Reference(s)]).unwrap()
            else {
                panic!()
            };
            assert_eq!(time(&e, parsed).unwrap(), ms);
        }
    }
    #[test]
    fn android_fraction_width_and_gmt_offsets() {
        let mut e = engine();
        let id = make(&mut e, "S SS SSS SSSS Z ZZZZ ZZZZZ");
        let d = date(&mut e, None, 789).unwrap();
        let Returned::Reference(s) =
            invoke(&mut e, id, "format", &[Register::Reference(d)]).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            String::from_utf16(&strings::contents(&e, s).unwrap()).unwrap(),
            "7 78 789 7890 +0000 GMT+00:00 +00:00"
        );
        let Returned::Reference(parsed) =
            invoke(&mut e, id, "parse", &[Register::Reference(s)]).unwrap()
        else {
            panic!()
        };
        assert_eq!(time(&e, parsed).unwrap(), 789);
    }
    #[test]
    fn strict_parse_error_and_lenient_date_rollover() {
        let mut e = engine();
        let id = make(&mut e, "yyyyMMdd");
        let arg = Register::Reference(e.new_string("20230229tail").unwrap());
        let Returned::Reference(parsed) = invoke(&mut e, id, "parse", &[arg]).unwrap() else {
            panic!()
        };
        assert_eq!(time(&e, parsed).unwrap(), 1_677_628_800_000);
        invoke(&mut e, id, "setLenient", &[Register::Word(0)]).unwrap();
        let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, id, "parse", &[arg])
        else {
            panic!()
        };
        assert!(matches!(
            invoke(&mut e, object, "getErrorOffset", &[]),
            Ok(Returned::Word(8))
        ));
    }
    #[test]
    fn construction_century_and_atomic_pattern() {
        let mut e = engine();
        let id = make(&mut e, "yyyy-MM-dd\u{27}T\u{27}HH:mm:ss");
        let old = invoke(&mut e, id, "toPattern", &[]).unwrap();
        let p = strings::create(&mut e, &"yyyyq".encode_utf16().collect::<Vec<_>>()).unwrap();
        assert!(matches!(
            invoke(&mut e, id, "applyPattern", &[Register::Reference(p)]),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(
            format!("{old:?}"),
            format!("{:?}", invoke(&mut e, id, "toPattern", &[]).unwrap())
        );
        let date = e.java_instances.values[&id].fields[&(
            OWNER.into(),
            "defaultCenturyStart".into(),
            "Ljava/util/Date;".into(),
        )]
            .clone();
        let Value::Reference(date) = date else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&date].fields[&(DATE.into(), "fastTime".into(), "J".into())],
            Value::Long(-1_572_782_400_000)
        );
        let other = make(&mut e, "yyyy\u{27}\u{27}MM");
        assert_ne!(id, other);
        assert!(e.java_instances.values[&id].fields.contains_key(&(
            OWNER.into(),
            "formatData".into(),
            "Ljava/text/DateFormatSymbols;".into()
        )));
    }
    #[test]
    fn construction_requires_explicit_environment() {
        let mut e = Engine::new().unwrap();
        crate::java::classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let p = strings::create(&mut e, &[121]).unwrap();
        assert!(matches!(
            constructor(&mut e, None, OWNER, ONE, &[Register::Reference(p)]),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
        e.configure_java_format_locale("US").unwrap();
        assert!(matches!(
            constructor(&mut e, None, OWNER, ONE, &[Register::Reference(p)]),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
        e.configure_guest_fixed_timezone(0).unwrap();
        assert!(matches!(
            constructor(&mut e, None, OWNER, ONE, &[Register::Reference(p)]),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
    }
}
#[cfg(test)]
mod locale_tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn category_and_explicit_locale_cross_year() {
        let mut e = Engine::new().unwrap();
        e.configure_java_format_locale("US").unwrap();
        let us = e.java_format_locale().unwrap();
        e.configure_java_format_locale("CHINA").unwrap();
        let china = e.java_format_locale().unwrap();
        e.configure_guest_fixed_timezone(-28800).unwrap();
        e.configure_clock(Duration::from_secs(978_309_000), Duration::ZERO)
            .unwrap();
        crate::java::classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let p = strings::create(&mut e, &[121]).unwrap();
        let id = constructor(
            &mut e,
            None,
            OWNER,
            TWO,
            &[Register::Reference(p), Register::Reference(us)],
        )
        .unwrap();
        assert_eq!(
            e.java_instances.values[&id].fields
                [&(OWNER.into(), "locale".into(), "Ljava/util/Locale;".into())],
            Value::Reference(us)
        );
        assert_eq!(
            e.java_instances.values[&id].fields
                [&(OWNER.into(), "defaultCenturyStartYear".into(), "I".into())],
            Value::Int(1920)
        );
        crate::java::classes::initialize_engine(&mut e, "java/util/Locale$Category", 1).unwrap();
        let Value::Reference(category) = e.java_methods.classes["java/util/Locale$Category"].fields
            [&("FORMAT".into(), "Ljava/util/Locale$Category;".into())]
        else {
            panic!()
        };
        assert!(
            matches!(default_locale(&mut e,&[Register::Reference(category)]).unwrap(),Returned::Reference(v) if v==china)
        );
    }
}
