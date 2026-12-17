//! Android 16 Locale.java:649–697,797–800,2809–2825,2949–2956.
//! Built-in constants and explicit selection of the default FORMAT locale.
use super::{
    charset::table,
    class_not_found::serial_fields,
    class_value::{new_default, store},
};
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

const LOCALE: &str = "java/util/Locale";
const TY: &str = "Ljava/util/Locale;";
const BASE: &str = "sun/util/locale/BaseLocale";
const BASE_TYPE: &str = "Lsun/util/locale/BaseLocale;";
const TEXT: &str = "Ljava/lang/String;";

impl Engine {
    /// Select FORMAT's default from the Android built-in Locale constants.
    /// No host locale, language property, or DISPLAY default is consulted.
    /// This does not supply localized date symbols or number-format data.
    pub fn configure_java_format_locale(&mut self, constant: &str) -> Result<(), Error> {
        if !NAMES.contains(&constant) && !["CHINA", "PRC", "TAIWAN"].contains(&constant) {
            return Err(Error::JavaDateEnvironmentUnavailable(format!(
                "unsupported FORMAT Locale constant: {constant}"
            )));
        }
        crate::java::classes::initialize_engine(self, LOCALE, self.current_tid)?;
        let value = self.java_methods.classes[LOCALE].fields[&(constant.into(), TY.into())].clone();
        let Value::Reference(id) = value else {
            return Err(Error::InvalidJavaObject("invalid Locale constant".into()));
        };
        store(
            self,
            LOCALE,
            "defaultFormatLocale",
            TY,
            Operand::Reference(id),
        )
    }

    /// Resolve the explicit FORMAT default as an actual guest Locale object.
    pub fn java_format_locale(&mut self) -> Result<u64, Error> {
        crate::java::classes::initialize_engine(self, LOCALE, self.current_tid)?;
        match self.java_methods.classes[LOCALE].fields[&("defaultFormatLocale".into(), TY.into())] {
            Value::Reference(id) if id != 0 => Ok(id),
            _ => Err(Error::JavaDateEnvironmentUnavailable(
                "FORMAT Locale requires Engine::configure_java_format_locale".into(),
            )),
        }
    }
}
pub(super) const NAMES: [&str; 19] = [
    "ENGLISH",
    "FRENCH",
    "GERMAN",
    "ITALIAN",
    "JAPANESE",
    "KOREAN",
    "CHINESE",
    "SIMPLIFIED_CHINESE",
    "TRADITIONAL_CHINESE",
    "FRANCE",
    "GERMANY",
    "ITALY",
    "JAPAN",
    "KOREA",
    "UK",
    "US",
    "CANADA",
    "CANADA_FRENCH",
    "ROOT",
];

// BaseLocale.java:265–278 and HashMap.hash. Only used for the initial
// constant array, whose cached hashes have not yet been computed.
fn spread(e: &mut Engine, id: u64) -> Result<u32, Error> {
    let mut h = 0u32;
    for name in ["language", "script", "region", "variant"] {
        let Value::Reference(s) =
            e.java_instances.values[&id].fields[&(BASE.into(), name.into(), TEXT.into())]
        else {
            return Err(Error::InvalidJavaField(name.into()));
        };
        h = h.wrapping_mul(31).wrapping_add(strings::hash_code(e, s)?);
    }
    if h != 0 {
        let field = MemberReference {
            owner: BASE_TYPE.into(),
            name: "hash".into(),
            descriptor: "I".into(),
        };
        fields::write_instance(e, BASE, "hashCode", &field, 0, id, Operand::Word(h))?;
    }
    Ok(h ^ (h >> 16))
}

pub(super) fn from_base(e: &mut Engine, base: u64) -> Result<u64, Error> {
    construct(e, &[LOCALE], |e, id, _| {
        assign(
            e,
            id,
            LOCALE,
            "baseLocale",
            BASE_TYPE,
            Value::Reference(base),
        )
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let map = new_default(e, LOCALE, "Ljava/util/HashMap;")?;
    store(
        e,
        LOCALE,
        "CONSTANT_LOCALES",
        "Ljava/util/Map;",
        Operand::Reference(map),
    )?;
    let field = MemberReference {
        owner: BASE_TYPE.into(),
        name: "constantBaseLocales".into(),
        descriptor: format!("[{BASE_TYPE}"),
    };
    let Operand::Reference(bases) = fields::read(e, LOCALE, &field, 2)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    let mut entries = Vec::with_capacity(NAMES.len());
    for (index, name) in (0_i32..).zip(NAMES) {
        let base = arrays::get_reference(e, bases, index)?;
        if base == 0 || entries.iter().any(|&(k, _)| k == base) {
            return Err(Error::InvalidJavaObject(
                "missing or repeated locale constant".into(),
            ));
        }
        let id = from_base(e, base)?;
        entries.push((base, id));
        store(e, LOCALE, name, TY, Operand::Reference(id))?;
    }
    // A default HashMap grows from 16 to 32 buckets at entry 13. The
    // constant keys have no tree bins, so the final chains retain put order.
    table::publish(e, map, 32, &entries, spread)?;
    for (alias, index) in [("CHINA", 7), ("PRC", 7), ("TAIWAN", 8)] {
        store(e, LOCALE, alias, TY, Operand::Reference(entries[index].1))?;
    }
    let serial = serial_fields(
        e,
        LOCALE,
        &[
            ("language", TEXT),
            ("country", TEXT),
            ("variant", TEXT),
            ("hashcode", "I"),
            ("script", TEXT),
            ("extensions", TEXT),
        ],
    )?;
    store(
        e,
        LOCALE,
        "serialPersistentFields",
        "[Ljava/io/ObjectStreamField;",
        Operand::Reference(serial),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes;
    #[test]
    fn explicit_format_default_and_timezone_are_independent_inputs() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert!(matches!(
            e.java_format_locale(),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
        assert!(matches!(
            e.guest_fixed_timezone(),
            Err(Error::JavaDateEnvironmentUnavailable(_))
        ));
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        assert!(e.guest_fixed_timezone().is_err());
        e.configure_java_format_locale("US").unwrap();
        let us = e.java_format_locale().unwrap();
        assert_eq!(
            Value::Reference(us),
            e.java_methods.classes[LOCALE].fields[&("US".into(), TY.into())]
        );
        assert_eq!(
            Value::Reference(0),
            e.java_methods.classes[LOCALE].fields[&("defaultDisplayLocale".into(), TY.into())]
        );
        e.configure_java_format_locale("CHINA").unwrap();
        assert_ne!(us, e.java_format_locale().unwrap());
        let china = e.java_format_locale().unwrap();
        assert!(e.configure_java_format_locale("host").is_err());
        assert_eq!(china, e.java_format_locale().unwrap());
        e.configure_guest_fixed_timezone(28_800).unwrap();
        assert!(e.configure_guest_fixed_timezone(64_801).is_err());
        assert_eq!(e.guest_fixed_timezone().unwrap(), 28_800);
        assert_eq!(china, e.java_format_locale().unwrap());
    }
    #[test]
    fn constants_retain_every_bucket_and_alias_after_resize() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, LOCALE, 1).unwrap();
        let reference = |v: &Value| {
            if let Value::Reference(id) = v {
                *id
            } else {
                panic!()
            }
        };
        let static_ref = |name: &str, ty: &str| {
            reference(&e.java_methods.classes[LOCALE].fields[&(name.into(), ty.into())])
        };
        let obj = |name| static_ref(name, TY);
        assert_eq!(obj("CHINA"), obj("SIMPLIFIED_CHINESE"));
        assert_eq!(obj("PRC"), obj("CHINA"));
        assert_eq!(obj("TAIWAN"), obj("TRADITIONAL_CHINESE"));
        assert_eq!(static_ref("defaultDisplayLocale", TY), 0);
        assert_eq!(static_ref("defaultFormatLocale", TY), 0);
        let serial = static_ref("serialPersistentFields", "[Ljava/io/ObjectStreamField;");
        assert_eq!(arrays::length(&e, serial).unwrap(), 6);
        let map = static_ref("CONSTANT_LOCALES", "Ljava/util/Map;");
        let field = |id, name: &str, ty: &str| {
            let instance = &e.java_instances.values[&id];
            instance.fields[&(instance.class.clone(), name.into(), ty.into())].clone()
        };
        for (name, n) in [("threshold", 24), ("size", 19), ("modCount", 19)] {
            assert_eq!(field(map, name, "I"), Value::Int(n));
        }
        let table = reference(&field(map, "table", "[Ljava/util/HashMap$Node;"));
        assert_eq!(arrays::length(&e, table).unwrap(), 32);
        // Independently calculated as language.hashCode() * 31^3 + region.hashCode() * 31.
        let hashes = [
            96_552_631,
            97_595_316,
            95_360_991,
            100_425_461,
            100_782_953,
            102_123_548,
            115_767_826,
            115_834_631,
            115_851_247,
            97_665_128,
            95_428_478,
            100_498_218,
            100_856_547,
            102_198_165,
            96_622_908,
            96_636_889,
            96_619_033,
            97_661_718,
            0,
        ];
        for bucket in 0..32 {
            let mut node = arrays::get_reference(&e, table, bucket).unwrap();
            for (name, hash) in NAMES.into_iter().zip(hashes) {
                let spread = hash ^ (hash >> 16);
                if spread & 31 != bucket {
                    continue;
                }
                let base = reference(&field(obj(name), "baseLocale", BASE_TYPE));
                assert_eq!(field(base, "hash", "I"), Value::Int(hash));
                assert_eq!(field(node, "hash", "I"), Value::Int(spread));
                assert_eq!(reference(&field(node, "key", "Ljava/lang/Object;")), base);
                assert_eq!(
                    reference(&field(node, "value", "Ljava/lang/Object;")),
                    obj(name)
                );
                node = reference(&field(node, "next", "Ljava/util/HashMap$Node;"));
            }
            assert_eq!(node, 0);
        }
    }
}
