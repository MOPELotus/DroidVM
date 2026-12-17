use super::{Register, Returned};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;

const GET: &str = "(Ljava/lang/String;)Ljava/lang/String;";
const DEFAULT: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
const BOOLEAN: &str = "(Ljava/lang/String;Z)Z";
const INT: &str = "(Ljava/lang/String;I)I";
const LONG: &str = "(Ljava/lang/String;J)J";

// Android 16 android_os_SystemProperties.cpp:86–94 calls libbase
// parseint.h:101–131. The base is chosen before strtoll reads a sign.
fn long(text: &str) -> Option<i64> {
    let input = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if let Some(digits) = input
        .strip_prefix("0x")
        .or_else(|| input.strip_prefix("0X"))
    {
        if !digits.as_bytes().first()?.is_ascii_hexdigit() {
            return None;
        }
        i64::from_str_radix(digits, 16).ok()
    } else {
        input.parse::<i64>().ok()
    }
}

pub(in crate::java) fn integer(text: &str) -> Option<i32> {
    i32::try_from(long(text)?).ok()
}

pub(in crate::java) fn boolean(value: Option<&str>, default: u32) -> u32 {
    match value {
        Some("1" | "true" | "y" | "yes" | "on") => 1,
        Some("0" | "false" | "n" | "no" | "off") => 0,
        _ => default,
    }
}

// Called only by DEX invoke-static after resolution and class initialization.
pub(super) fn invoke(
    e: &mut Engine,
    method: &Method,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use Register::{Reference, Word};
    if method.code.is_some() || method.access_flags & 0x528 != 0x108 {
        return Ok(None);
    }
    let signature = (method.name.as_str(), method.descriptor.as_str());
    match signature {
        ("native_set", "(Ljava/lang/String;Ljava/lang/String;)V") => {
            return Err(Error::JavaLinkingUnavailable(
                "SystemProperties.native_set: read-only property store".into(),
            ))
        }
        ("native_get", GET | DEFAULT)
        | ("native_get_boolean", BOOLEAN)
        | ("native_get_int", INT)
        | ("native_get_long", LONG) => (),
        _ => return Ok(None),
    }
    let invalid = || Error::InvalidJavaMethod("invalid SystemProperties arguments".into());
    let [Reference(key), rest @ ..] = args else {
        return Err(invalid());
    };
    let units = strings::contents(e, *key)?;
    let value = String::from_utf16(&units)
        .ok()
        .and_then(|key| e.properties.text(&key))
        .map(str::to_owned);
    let value = value.as_deref();
    Ok(Some(match (signature.1, rest) {
        (GET, []) => Returned::Reference(e.new_string(value.unwrap_or_default())?),
        (DEFAULT, [default]) => {
            let id = match default {
                Reference(id) if *id == 0 || strings::is_string(e, *id) => *id,
                Word(0) => 0,
                _ => return Err(invalid()),
            };
            Returned::Reference(match value {
                Some(text) => e.new_string(text)?,
                None => id,
            })
        }
        (BOOLEAN, [Word(d)]) => Returned::Word(boolean(value, *d)),
        (INT, [Word(d)]) => Returned::Word(value.and_then(integer).map_or(*d, |n| n as u32)),
        (LONG, [Word(lo), Word(hi)]) => Returned::Wide(
            value
                .and_then(long)
                .map_or(u64::from(*lo) | (u64::from(*hi) << 32), |n| n as u64),
        ),
        _ => return Err(invalid()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Register::{Reference, Word};

    fn call(e: &mut Engine, name: &str, descriptor: &str, args: &[Register]) -> Returned {
        let m = Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0x109,
            code: None,
        };
        invoke(e, &m, args).unwrap().unwrap()
    }

    #[test]
    fn string_results_and_defaults() {
        let mut e = Engine::new().unwrap();
        let k = Reference(e.new_string("key").unwrap());
        let d = e.new_string("fallback").unwrap();
        let Returned::Reference(empty) = call(&mut e, "native_get", GET, &[k]) else {
            panic!()
        };
        assert!(strings::contents(&e, empty).unwrap().is_empty());
        for (arg, id) in [(Reference(d), d), (Reference(0), 0), (Word(0), 0)] {
            assert_eq!(
                call(&mut e, "native_get", DEFAULT, &[k, arg]),
                Returned::Reference(id)
            );
        }
        let text = "\u{754c}".repeat(30) + "!";
        e.properties.test_value(&text).unwrap();
        assert!(e.properties.test_value(&"\u{e9}".repeat(46)).is_err());
        for (sig, args) in [(GET, vec![k]), (DEFAULT, vec![k, Reference(d)])] {
            let Returned::Reference(id) = call(&mut e, "native_get", sig, &args) else {
                panic!()
            };
            assert_eq!(
                String::from_utf16(&strings::contents(&e, id).unwrap()).unwrap(),
                text
            );
        }
        let set = Method {
            name: "native_set".into(),
            descriptor: "(Ljava/lang/String;Ljava/lang/String;)V".into(),
            access_flags: 0x109,
            code: None,
        };
        assert!(matches!(
            invoke(&mut e, &set, &[k, Reference(d)]),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }

    #[test]
    fn typed_results() {
        let mut e = Engine::new().unwrap();
        let k = Reference(e.new_string("key").unwrap());
        for (values, d, expected) in [
            ("1 true y yes on", 0, 1),
            ("0 false n no off", 1, 0),
            ("TRUE 2 unknown", 1, 1),
            ("TRUE 2 unknown", 0, 0),
        ] {
            for value in values.split_whitespace() {
                e.properties.test_value(value).unwrap();
                assert_eq!(
                    call(&mut e, "native_get_boolean", BOOLEAN, &[k, Word(d)]),
                    Returned::Word(expected)
                );
            }
        }
        for (value, n) in [
            ("-2147483648", i32::MIN),
            ("2147483647", i32::MAX),
            ("2147483648", 7),
            ("-2147483649", 7),
            ("0x10", 16),
            (" \t\x0b\x0c\r\n0X7fFFffFF", i32::MAX),
            ("0x80000000", 7),
            ("0x+1", 7),
            ("-0x2", 7),
            ("+0x2", 7),
            ("0x", 7),
            ("  -12", -12),
            ("1 ", 7),
            ("\u{00a0}5", 7),
            ("12a", 7),
            ("+012", 12),
        ] {
            e.properties.test_value(value).unwrap();
            assert_eq!(
                call(&mut e, "native_get_int", INT, &[k, Word(7)]),
                Returned::Word(n as u32)
            );
        }
        let d = 0x1234_5678_8765_4321;
        for (value, n) in [
            ("-9223372036854775808", i64::MIN),
            ("9223372036854775807", i64::MAX),
            ("9223372036854775808", d),
            ("-9223372036854775809", d),
            ("invalid", d),
            ("0x7fffffffffffffff", i64::MAX),
            ("0x8000000000000000", d),
            ("0xffffffffffffffff", d),
            ("  010", 10),
        ] {
            e.properties.test_value(value).unwrap();
            assert_eq!(
                call(
                    &mut e,
                    "native_get_long",
                    LONG,
                    &[k, Word(0x8765_4321), Word(0x1234_5678)]
                ),
                Returned::Wide(n as u64)
            );
        }
    }
}
