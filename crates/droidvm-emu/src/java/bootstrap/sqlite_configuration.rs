//! Android 16 SQLiteDatabaseConfiguration.java:43–165,218–220,231–236.
mod copy;
pub(super) mod journal;
use super::{class_value::store, locale_list, new_default};
use crate::java::{
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine, Error};
pub(in crate::java) use copy::copy;

pub(in crate::java) const OWNER: &str = "android/database/sqlite/SQLiteDatabaseConfiguration";
const STRING: &str = "Ljava/lang/String;";
const LOCALE: &str = "Ljava/util/Locale;";
const MAP: &str = "Landroid/util/ArrayMap;";
const LIST: &str = "Ljava/util/ArrayList;";
const PATTERN: &str = "Ljava/util/regex/Pattern;";
const EMAIL: &str = "EMAIL_IN_DB_PATTERN";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let expression = r"[\w\.\-]+@[\w\.\-]+";
    let text = e.intern_utf16_string(&expression.encode_utf16().collect::<Vec<_>>())?;
    let pattern = e.compile_ascii_pattern(text)?;
    store(e, OWNER, EMAIL, PATTERN, Operand::Reference(pattern))
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid database configuration".into())
}

fn label(e: &mut Engine, path: u64) -> Result<u64, Error> {
    if !strings::contents(e, path)?.contains(&u16::from(b'@')) {
        return Ok(path);
    }
    let Value::Reference(pattern) =
        e.java_methods.classes[OWNER].fields[&(EMAIL.into(), PATTERN.into())]
    else {
        return Err(invalid());
    };
    e.replace_all_ascii(pattern, path, &"XX@YY".encode_utf16().collect::<Vec<_>>())
}

fn initialize_collections(e: &mut Engine, id: u64) -> Result<(), Error> {
    for (field, ty) in [
        ("customScalarFunctions", MAP),
        ("customAggregateFunctions", MAP),
        ("perConnectionSql", LIST),
    ] {
        let child = new_default(e, OWNER, ty)?;
        assign(e, id, OWNER, field, ty, Value::Reference(child))?;
    }
    for field in ["lookasideSlotSize", "lookasideSlotCount"] {
        assign(e, id, OWNER, field, "I", Value::Int(-1))?;
    }
    assign(
        e,
        id,
        OWNER,
        "idleConnectionTimeoutMs",
        "J",
        Value::Long(i64::MAX),
    )
}

pub(in crate::java) fn new(e: &mut Engine, path: u64, flags: i32) -> Result<u64, Error> {
    construct(e, &[OWNER], |e, id, owner| {
        initialize_collections(e, id)?;
        if path == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, "path must not be null.")?,
            });
        }
        if !strings::is_string(e, path) {
            return Err(invalid());
        }
        assign(e, id, owner, "path", STRING, Value::Reference(path))?;
        let sanitized = label(e, path)?;
        assign(e, id, owner, "label", STRING, Value::Reference(sanitized))?;
        assign(e, id, owner, "openFlags", "I", Value::Int(flags))?;
        assign(e, id, owner, "maxSqlCacheSize", "I", Value::Int(25))?;
        let locale = locale_list::default_locale(e)?;
        assign(e, id, owner, "locale", LOCALE, Value::Reference(locale))
    })
}

pub(super) fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.class == OWNER && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(OWNER.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

pub(in crate::java) fn is_in_memory(e: &Engine, id: u64) -> Result<bool, Error> {
    let Value::Reference(path) = field(e, id, "path", STRING)? else {
        return Err(invalid());
    };
    let text = strings::contents(e, path)?;
    Ok(text
        .iter()
        .map(|&c| if (65..=90).contains(&c) { c + 32 } else { c })
        .eq(":memory:".encode_utf16()))
}

impl Engine {
    /// Build a guest database configuration. No database is opened.
    pub fn new_sqlite_configuration(&mut self, path: u64, flags: i32) -> Result<u64, Error> {
        new(self, path, flags)
    }
    /// Construct a separate SQLite configuration with the same parameter values.
    pub fn copy_sqlite_configuration(&mut self, other: u64) -> Result<u64, Error> {
        copy(self, other)
    }

    /// Test the exact case-insensitive Android in-memory name.
    pub fn sqlite_is_in_memory(&self, configuration: u64) -> Result<bool, Error> {
        is_in_memory(self, configuration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn engine() -> Engine {
        let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[
            "user.language=en".into()
        ]))
        .unwrap();
        e
    }
    fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let Value::Reference(value) = field(e, id, name, ty).unwrap() else {
            panic!()
        };
        value
    }
    #[test]
    fn configuration_initializes_independent_collections_and_uses_guest_default_locale() {
        let mut e = engine();
        e.configure_java_format_locale("CANADA_FRENCH").unwrap();
        let path = e.new_string(":mEmOrY:").unwrap();
        let a = new(&mut e, path, 0x1000_0001).unwrap();
        let b = new(&mut e, path, 0).unwrap();
        assert!(is_in_memory(&e, a).unwrap());
        assert_eq!(reference(&e, a, "label", STRING), path);
        assert_eq!(reference(&e, a, "path", STRING), path);
        assert_eq!(
            field(&e, a, "locale", LOCALE).unwrap(),
            e.java_methods.classes["java/util/Locale"].fields[&("US".into(), LOCALE.into())]
        );
        assert_eq!(
            field(&e, a, "idleConnectionTimeoutMs", "J").unwrap(),
            Value::Long(i64::MAX)
        );
        for (key, expected) in [
            ("lookasideSlotSize", -1),
            ("lookasideSlotCount", -1),
            ("maxSqlCacheSize", 25),
            ("openFlags", 0x1000_0001),
        ] {
            assert_eq!(field(&e, a, key, "I").unwrap(), Value::Int(expected));
        }
        let mut distinct = std::collections::HashSet::new();
        for id in [a, b] {
            for (key, ty) in [
                ("customScalarFunctions", MAP),
                ("customAggregateFunctions", MAP),
                ("perConnectionSql", LIST),
            ] {
                let collection = reference(&e, id, key, ty);
                assert_ne!(collection, 0);
                assert!(distinct.insert(collection));
            }
        }
    }

    #[test]
    fn only_redacts_matching_addresses_in_the_log_label() {
        let mut e = engine();
        for (raw, expected) in [
            ("a-b@x.y/q@f.db", "XX@YY/XX@YY"),
            ("user@/db", "user@/db"),
            ("/数据/abc.db", "/数据/abc.db"),
            ("/db/:memory:", "/db/:memory:"),
        ] {
            let path = e.new_string(raw).unwrap();
            let id = new(&mut e, path, 0).unwrap();
            assert!(!is_in_memory(&e, id).unwrap());
            assert_eq!(reference(&e, id, "path", STRING), path);
            let label = reference(&e, id, "label", STRING);
            assert_eq!(label == path, raw == expected);
            assert_eq!(
                String::from_utf16(&strings::contents(&e, label).unwrap()).unwrap(),
                expected
            );
        }
        let unicode = e.new_string("/用户@例子/").unwrap();
        assert!(matches!(
            new(&mut e, unicode, 0),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }

    #[test]
    fn null_path_throws_and_missing_properties_do_not_fall_back_to_format() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let Err(Error::UncaughtJavaException { object }) = new(&mut e, 0, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        e.configure_java_format_locale("US").unwrap();
        let path = e.new_string("db").unwrap();
        assert!(new(&mut e, path, 0).is_err());
        assert!(is_in_memory(&e, path).is_err());
    }
}
