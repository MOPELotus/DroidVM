//! Android 16 libcore BaseLocale.java:48–105,137–158. The built-in
//! constants use literals and bypass normalization and the dynamic cache.
use super::class_value::store;
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const BASE: &str = "sun/util/locale/BaseLocale";
const ARRAY: &str = "[Lsun/util/locale/BaseLocale;";
const TEXT: &str = "Ljava/lang/String;";
const CONSTANTS: [(&str, &str); 19] = [
    ("en", ""),
    ("fr", ""),
    ("de", ""),
    ("it", ""),
    ("ja", ""),
    ("ko", ""),
    ("zh", ""),
    ("zh", "CN"),
    ("zh", "TW"),
    ("fr", "FR"),
    ("de", "DE"),
    ("it", "IT"),
    ("ja", "JP"),
    ("ko", "KR"),
    ("en", "GB"),
    ("en", "US"),
    ("en", "CA"),
    ("fr", "CA"),
    ("", ""),
];

pub(super) fn normalized(
    e: &mut Engine,
    language: &str,
    script: &str,
    region: &str,
) -> Result<u64, Error> {
    construct(e, &[BASE], |e, id, _| {
        for (key, text) in [
            ("language", language),
            ("script", script),
            ("region", region),
            ("variant", ""),
        ] {
            let literal = e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())?;
            assign(e, id, BASE, key, TEXT, Value::Reference(literal))?;
        }
        Ok(())
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let key = ("constantBaseLocales".into(), ARRAY.into());
    if let Value::Reference(id) = e.java_methods.classes[BASE].fields[&key] {
        if id != 0 {
            return Ok(());
        }
    }
    let array = arrays::allocate(e, BASE, ARRAY, CONSTANTS.len() as i32)?;
    for (index, (language, region)) in (0_i32..).zip(CONSTANTS) {
        let object = normalized(e, language, "", region)?;
        arrays::put_reference(e, array, index, object)?;
    }
    store(
        e,
        BASE,
        "constantBaseLocales",
        ARRAY,
        Operand::Reference(array),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction};
    #[test]
    fn constants_are_distinct_and_share_literal_strings() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, BASE, 1).unwrap();
        let Value::Reference(arr) =
            e.java_methods.classes[BASE].fields[&("constantBaseLocales".into(), ARRAY.into())]
        else {
            panic!()
        };
        assert_eq!(arrays::length(&e, arr).unwrap(), 19);
        let mut ids = std::collections::HashSet::new();
        let mut tags = Vec::new();
        let empty = e.intern_utf16_string(&[]).unwrap();
        for i in 0..19 {
            let id = arrays::get_reference(&e, arr, i).unwrap();
            assert!(ids.insert(id));
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, Construction::Complete);
            let field = |key: &str| {
                let Value::Reference(value) = obj.fields[&(BASE.into(), key.into(), TEXT.into())]
                else {
                    panic!()
                };
                value
            };
            for key in ["variant", "script"] {
                assert_eq!(field(key), empty);
            }
            let read = |key| {
                String::from_utf16(&crate::strings::contents(&e, field(key)).unwrap()).unwrap()
            };
            tags.push(format!("{}{}", read("language"), read("region")));
            assert_eq!(
                obj.fields[&(BASE.into(), "hash".into(), "I".into())],
                Value::Int(0)
            );
        }
        assert_eq!(
            tags,
            [
                "en", "fr", "de", "it", "ja", "ko", "zh", "zhCN", "zhTW", "frFR", "deDE", "itIT",
                "jaJP", "koKR", "enGB", "enUS", "enCA", "frCA", ""
            ]
        );
    }
}
