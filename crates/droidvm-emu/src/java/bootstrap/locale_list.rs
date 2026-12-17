//! Android 16 LocaleList.java:42–50,183–186,261–274,312–315,385,501–510.
mod defaults;
mod minikin;
pub(super) mod single;
use super::{
    base_locale,
    class_value::{new_default, store},
    locale, parcelling,
};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
pub(super) use defaults::initialize_default;
pub(in crate::java) use defaults::{adjusted_default, default_locale, language_tags};
pub(in crate::java) use minikin::paint_locale_id;

const LIST: &str = "android/os/LocaleList";
const LIST_TYPE: &str = "Landroid/os/LocaleList;";
const LOCALE: &str = "Ljava/util/Locale;";
const ARRAY: &str = "[Ljava/util/Locale;";
const TEXT: &str = "Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let save = |e: &mut Engine, name, ty, id| store(e, LIST, name, ty, Operand::Reference(id));
    let empty = arrays::allocate(e, LIST, ARRAY, 0)?;
    save(e, "sEmptyList", ARRAY, empty)?;
    let list = construct(e, &[LIST], |e, id, _| {
        assign(e, id, LIST, "mList", ARRAY, Value::Reference(empty))?;
        let text = e.intern_utf16_string(&[])?;
        assign(
            e,
            id,
            LIST,
            "mStringRepresentation",
            TEXT,
            Value::Reference(text),
        )
    })?;
    save(e, "sEmptyLocaleList", LIST_TYPE, list)?;
    parcelling::creator(e, LIST)?;

    // Only the resulting fields for these three fixed tags are modeled.
    // No general language-tag parser or libcore soft-reference cache.
    classes::initialize_engine(e, "java/util/Locale", e.current_tid)?;
    for (name, language, script, region) in [
        ("LOCALE_EN_XA", "en", "", "XA"),
        ("LOCALE_AR_XB", "ar", "", "XB"),
        ("EN_LATN", "en", "Latn", ""),
    ] {
        let base = base_locale::normalized(e, language, script, region)?;
        let value = locale::from_base(e, base)?;
        save(e, name, LOCALE, value)?;
    }
    let lock = new_default(e, LIST, "Ljava/lang/Object;")?;
    save(e, "sLock", "Ljava/lang/Object;", lock)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_list_and_fixed_locales_do_not_choose_a_default() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, LIST, 1).unwrap();
        let as_ref = |v: &Value| {
            if let Value::Reference(id) = v {
                *id
            } else {
                panic!()
            }
        };
        let field = |name: &str, ty: &str| {
            as_ref(&e.java_methods.classes[LIST].fields[&(name.into(), ty.into())])
        };
        let get = |id, key: &str, ty: &str| {
            let instance = &e.java_instances.values[&id];
            as_ref(&instance.fields[&(instance.class.clone(), key.into(), ty.into())])
        };
        let array = field("sEmptyList", ARRAY);
        assert_eq!(arrays::length(&e, array).unwrap(), 0);
        let list = field("sEmptyLocaleList", LIST_TYPE);
        assert_eq!(get(list, "mList", ARRAY), array);
        let read = |id, key| {
            String::from_utf16(&crate::strings::contents(&e, get(id, key, TEXT)).unwrap()).unwrap()
        };
        assert_eq!(read(list, "mStringRepresentation"), "");
        for (name, tag) in [
            ("LOCALE_EN_XA", "en-XA"),
            ("LOCALE_AR_XB", "ar-XB"),
            ("EN_LATN", "en-Latn"),
        ] {
            let base = get(
                field(name, LOCALE),
                "baseLocale",
                "Lsun/util/locale/BaseLocale;",
            );
            let values = ["language", "script", "region", "variant"].map(|k| read(base, k));
            assert_eq!(
                values
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("-"),
                tag
            );
        }
        assert_ne!(field("sLock", "Ljava/lang/Object;"), 0);
        assert_eq!(field("sDefaultLocaleList", LIST_TYPE), 0);
        assert_eq!(field("sLastDefaultLocale", LOCALE), 0);
    }
}

#[cfg(test)]
mod adjusted_tests;
