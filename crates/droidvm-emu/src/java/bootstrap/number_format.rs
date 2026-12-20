//! Android 16 NumberFormat.java:344, 547–565, 980–995 and DecimalFormat.java:
//! 861–889, 3098–3116, 3233–3250, 4107–4246. Built-in FORMAT locales only.
use crate::java::{
    bytecode::{Register, Returned},
    constructors::{assign, class_value::construct, throwable},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const NUMBER: &str = "java/text/NumberFormat";
const DECIMAL: &str = "java/text/DecimalFormat";
const SYMBOLS: &str = "java/text/DecimalFormatSymbols";
const SYMBOL_TYPE: &str = "Ljava/text/DecimalFormatSymbols;";
const FACTORY: &str = "()Ljava/text/NumberFormat;";
const EXPLICIT: &str = "(Ljava/util/Locale;)Ljava/text/NumberFormat;";
const LONG: &str = "(J)Ljava/lang/String;";
const MIN: &str = "minimumIntegerDigits";
const MAX: &str = "maximumIntegerDigits";
const GROUP: &str = "groupingUsed";
const PARSE: &str = "parseIntegerOnly";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid integer formatter or invocation".into())
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let factories = [
        ("getIntegerInstance", FACTORY, 25),
        ("getIntegerInstance", EXPLICIT, 9),
        ("format", LONG, 17),
    ];
    let accessors = [
        ("setGroupingUsed", "(Z)V", 1),
        ("isGroupingUsed", "()Z", 1),
        ("setParseIntegerOnly", "(Z)V", 1),
        ("isParseIntegerOnly", "()Z", 1),
        ("setMinimumIntegerDigits", "(I)V", 1),
        ("getMinimumIntegerDigits", "()I", 1),
        ("setMaximumIntegerDigits", "(I)V", 1),
        ("getMaximumIntegerDigits", "()I", 1),
        ("getMinimumFractionDigits", "()I", 1),
        ("getMaximumFractionDigits", "()I", 1),
    ];
    let base = owner == NUMBER;
    let concrete = owner == DECIMAL;
    factories
        .into_iter()
        .filter(move |_| base)
        .chain(accessors.into_iter().filter(move |_| base || concrete))
        .map(|(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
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
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|v| {
                v.name == name
                    && v.descriptor == desc
                    && v.access_flags == m.access_flags
                    && v.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

// DecimalFormatSymbols.java:825–921 selects locale data. These built-ins all
// use Latin digits, a minus sign and groups of three. Keep the two French
// separators distinct (CLDR fr vs fr_CA).
fn separator(e: &Engine, locale: u64) -> Result<char, Error> {
    let fields = &e
        .java_methods
        .classes
        .get("java/util/Locale")
        .ok_or_else(invalid)?
        .fields;
    let constant = super::locale::NAMES
        .into_iter()
        .find(|name| {
            fields.get(&((*name).into(), "Ljava/util/Locale;".into()))
                == Some(&Value::Reference(locale))
        })
        .ok_or_else(|| Error::JavaDateEnvironmentUnavailable("unsupported number Locale".into()))?;
    Ok(match constant {
        "FRENCH" | "FRANCE" => '\u{202f}',
        "CANADA_FRENCH" => '\u{a0}',
        "GERMAN" | "GERMANY" | "ITALIAN" | "ITALY" => '.',
        _ => ',',
    })
}

pub(in crate::java) fn integer(e: &mut Engine, locale: u64, grouping: bool) -> Result<u64, Error> {
    if locale == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let group = separator(e, locale)?;
    let symbols = construct(e, &[SYMBOLS], |e, id, owner| {
        assign(
            e,
            id,
            owner,
            "locale",
            "Ljava/util/Locale;",
            Value::Reference(locale),
        )?;
        assign(
            e,
            id,
            owner,
            "groupingSeparator",
            "C",
            Value::Char(group as u16),
        )
    })?;
    construct(
        e,
        &["java/text/Format", NUMBER, DECIMAL],
        |e, id, owner| match owner {
            NUMBER => {
                assign(e, id, owner, GROUP, "Z", Value::Boolean(grouping))?;
                assign(e, id, owner, PARSE, "Z", Value::Boolean(true))
            }
            DECIMAL => {
                for key in ["minimumFractionDigits", "maximumFractionDigits"] {
                    assign(e, id, owner, key, "I", Value::Int(0))?;
                }
                assign(e, id, owner, MIN, "I", Value::Int(1))?;
                assign(e, id, owner, MAX, "I", Value::Int(i32::MAX))?;
                assign(
                    e,
                    id,
                    owner,
                    "symbols",
                    SYMBOL_TYPE,
                    Value::Reference(symbols),
                )
            }
            _ => Ok(()),
        },
    )
}

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|o| o.construction == Construction::Complete)
        .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn digits(e: &Engine, id: u64, name: &str) -> Result<i32, Error> {
    match field(e, id, DECIMAL, name, "I")? {
        Value::Int(n) if n >= 0 => Ok(n),
        _ => Err(invalid()),
    }
}

fn render(e: &mut Engine, id: u64, number: i64) -> Result<Returned, Error> {
    let min = digits(e, id, MIN)? as usize;
    let max = digits(e, id, MAX)? as usize;
    if min > 65536 {
        return Err(Error::JavaDateEnvironmentUnavailable(
            "integer format width exceeds guest limit".into(),
        ));
    }
    let Value::Boolean(grouping) = field(e, id, NUMBER, GROUP, "Z")? else {
        return Err(invalid());
    };
    let Value::Reference(symbols) = field(e, id, DECIMAL, "symbols", SYMBOL_TYPE)? else {
        return Err(invalid());
    };
    let Value::Char(separator) = field(e, symbols, SYMBOLS, "groupingSeparator", "C")? else {
        return Err(invalid());
    };
    let separator = char::from_u32(u32::from(separator)).ok_or_else(invalid)?;
    let all = format!("{:0min$}", number.unsigned_abs());
    let visible = if max == 0 {
        "0"
    } else {
        &all[all.len().saturating_sub(max)..]
    };
    let mut text = String::new();
    if number < 0 {
        text.push('-');
    }
    for (i, c) in visible.chars().enumerate() {
        if grouping && i != 0 && (visible.len() - i) % 3 == 0 {
            text.push(separator);
        }
        text.push(c);
    }
    e.new_string(&text).map(Returned::Reference)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    let Some(id) = receiver else {
        if name != "getIntegerInstance" {
            return Err(invalid());
        }
        let locale = match (desc, args) {
            (FACTORY, []) => e.java_format_locale()?,
            (EXPLICIT, [Reference(id)]) => *id,
            (EXPLICIT, [Word(0)]) => 0,
            _ => return Err(invalid()),
        };
        return integer(e, locale, true).map(Returned::Reference);
    };
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|o| o.class == DECIMAL && o.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    match (name, desc, args) {
        ("format", LONG, [Word(lo), Word(hi)]) => {
            render(e, id, (u64::from(*lo) | (u64::from(*hi) << 32)) as i64)
        }
        ("setGroupingUsed" | "setParseIntegerOnly", "(Z)V", [Word(value)]) => {
            let key = if name == "setGroupingUsed" {
                GROUP
            } else {
                PARSE
            };
            assign(e, id, NUMBER, key, "Z", Value::Boolean(*value != 0))?;
            Ok(Returned::Void)
        }
        ("isGroupingUsed" | "isParseIntegerOnly", "()Z", []) => {
            let key = if name == "isGroupingUsed" {
                GROUP
            } else {
                PARSE
            };
            let Value::Boolean(flag) = field(e, id, NUMBER, key, "Z")? else {
                return Err(invalid());
            };
            Ok(Returned::Word(u32::from(flag)))
        }
        ("setMinimumIntegerDigits" | "setMaximumIntegerDigits", "(I)V", [Word(raw)]) => {
            let value = (*raw as i32).max(0);
            let (key, other, update) = if name == "setMinimumIntegerDigits" {
                (MIN, MAX, value > digits(e, id, MAX)?)
            } else {
                (MAX, MIN, value < digits(e, id, MIN)?)
            };
            if update {
                assign(e, id, DECIMAL, other, "I", Value::Int(value))?;
            }
            assign(e, id, DECIMAL, key, "I", Value::Int(value))?;
            Ok(Returned::Void)
        }
        ("getMaximumFractionDigits", "()I", []) => {
            Ok(Returned::Word(
                digits(e, id, "maximumFractionDigits")? as u32
            ))
        }
        ("getMinimumFractionDigits", "()I", []) => {
            Ok(Returned::Word(
                digits(e, id, "minimumFractionDigits")? as u32
            ))
        }
        ("getMinimumIntegerDigits", "()I", []) => Ok(Returned::Word(digits(e, id, MIN)? as u32)),
        ("getMaximumIntegerDigits", "()I", []) => Ok(Returned::Word(digits(e, id, MAX)? as u32)),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jni, strings};
    use Register::Word;

    fn text(e: &mut Engine, id: u64, value: i64) -> String {
        let args = [Word(value as u32), Word((value >> 32) as u32)];
        let Returned::Reference(raw) = invoke(e, Some(id), "format", LONG, &args).unwrap() else {
            panic!()
        };
        String::from_utf16(&strings::contents(e, raw).unwrap()).unwrap()
    }

    #[test]
    fn guest_locale_and_integer_digits_are_snapshotted_per_formatter() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            invoke(&mut e, None, "getIntegerInstance", FACTORY, &[]),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
        e.configure_java_format_locale("US").unwrap();
        let Returned::Reference(us) =
            invoke(&mut e, None, "getIntegerInstance", FACTORY, &[]).unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            invoke(&mut e, Some(us), "getMaximumFractionDigits", "()I", &[]).unwrap(),
            Returned::Word(0)
        ));
        assert!(matches!(
            invoke(&mut e, Some(us), "isParseIntegerOnly", "()Z", &[]).unwrap(),
            Returned::Word(1)
        ));
        // JDK 21 NumberFormat.getIntegerInstance(locale).format(long).
        for (locale, expected) in [
            ("CHINA", "-1,234"),
            ("ITALY", "-1.234"),
            ("GERMANY", "-1.234"),
            ("FRANCE", "-1\u{202f}234"),
            ("CANADA_FRENCH", "-1\u{a0}234"),
        ] {
            e.configure_java_format_locale(locale).unwrap();
            let id = e.java_format_locale().unwrap();
            let Returned::Reference(form) = invoke(
                &mut e,
                None,
                "getIntegerInstance",
                EXPLICIT,
                &[Register::Reference(id)],
            )
            .unwrap() else {
                panic!()
            };
            assert_eq!(text(&mut e, form, -1234), expected);
        }
        assert_eq!(text(&mut e, us, i64::MIN), "-9,223,372,036,854,775,808");
        invoke(&mut e, Some(us), "setGroupingUsed", "(Z)V", &[Word(0)]).unwrap();
        invoke(
            &mut e,
            Some(us),
            "setMinimumIntegerDigits",
            "(I)V",
            &[Word(5)],
        )
        .unwrap();
        assert_eq!(text(&mut e, us, -12), "-00012");
        invoke(
            &mut e,
            Some(us),
            "setMaximumIntegerDigits",
            "(I)V",
            &[Word(2)],
        )
        .unwrap();
        assert_eq!(text(&mut e, us, 1901), "01");
        assert_eq!(text(&mut e, us, 0), "00");
        assert!(matches!(
            invoke(&mut e, None, "getIntegerInstance", EXPLICIT, &[Word(0)]),
            Err(Error::UncaughtJavaException { .. })
        ));
    }

    fn call(e: &mut Engine, slot: u32, args: &[u64]) -> u64 {
        let env = jni::install_env(e).unwrap().0;
        e.set_ret(env).unwrap();
        for (i, value) in args.iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32 + 1), *value).unwrap();
        }
        jni::guest_call(e, slot).unwrap();
        assert_eq!(jni::pending(e), None);
        e.reg(0).unwrap()
    }

    #[test]
    fn jni_integer_factory_returns_decimal_format_and_accepts_long_arguments() {
        let mut e = Engine::new().unwrap();
        jni::install_jvm(&mut e).unwrap();
        e.configure_java_format_locale("GERMANY").unwrap();
        let [class, factory, factory_desc, format, long] =
            [NUMBER, "getIntegerInstance", FACTORY, "format", LONG].map(|s| {
                let bytes = format!("{s}\0");
                let p = e.alloc_data(bytes.len() as u64, 8).unwrap();
                e.write(p, bytes.as_bytes()).unwrap();
                p
            });
        let mirror = call(&mut e, 6, &[class]);
        let method = call(&mut e, 113, &[mirror, factory, factory_desc]);
        let id = call(&mut e, 114, &[mirror, method]);
        let object = jni::resolve_reference(&e, id).unwrap();
        assert_eq!(e.java_instances.values[&object].class, DECIMAL);
        let method = call(&mut e, 33, &[mirror, format, long]);
        let s = call(&mut e, 34, &[id, method, 4_294_967_297]);
        let s = jni::resolve_reference(&e, s).unwrap();
        assert_eq!(
            String::from_utf16(&strings::contents(&e, s).unwrap()).unwrap(),
            "4.294.967.297"
        );
    }
}
