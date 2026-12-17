use super::*;
use crate::java::{monitor, values::Value};
use crate::java_properties::fixture_plan;
const HOLDER: &str = "java/util/Locale$NoImagePreloadHolder";
const LANG: &str = "java/util/Locale";

fn engine(props: &[&str]) -> Engine {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    let extra = props
        .iter()
        .map(|s| (*s).to_owned())
        .collect::<Vec<String>>();
    e.configure_java_properties(fixture_plan(&extra)).unwrap();
    e
}
fn entry(e: &Engine, owner: &str, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) = e.java_methods.classes[owner].fields[&(name.into(), ty.into())]
    else {
        panic!()
    };
    value
}
fn tag(e: &Engine, list: u64) -> String {
    String::from_utf16(&crate::strings::contents(e, language_tags(e, list).unwrap()).unwrap())
        .unwrap()
}
#[test]
fn guest_properties_select_a_cloned_default_independent_of_format() {
    let mut e = engine(&["user.language=en"]);
    e.configure_java_format_locale("CANADA_FRENCH").unwrap();
    let first = e.adjusted_default_locale_list().unwrap();
    assert_eq!(tag(&e, first), "en-US");
    let us = entry(&e, LANG, "US", LOCALE);
    assert_eq!(entry(&e, HOLDER, "defaultLocale", LOCALE), us);
    assert_eq!(entry(&e, LIST, "sLastDefaultLocale", LOCALE), us);
    for name in ["sDefaultLocaleList", "sDefaultAdjustedLocaleList"] {
        assert_eq!(entry(&e, LIST, name, LIST_TYPE), first);
    }
    let Value::Reference(array) =
        e.java_instances.values[&first].fields[&(LIST.into(), "mList".into(), ARRAY.into())]
    else {
        panic!()
    };
    assert_eq!(arrays::length(&e, array).unwrap(), 1);
    let clone = arrays::get_reference(&e, array, 0).unwrap();
    assert_ne!(us, clone);
    let field = |id, key: &str, ty: &str| {
        e.java_instances.values[&id].fields[&(LANG.into(), key.into(), ty.into())].clone()
    };
    for (key, ty) in [
        ("baseLocale", "Lsun/util/locale/BaseLocale;"),
        ("hashCodeValue", "I"),
    ] {
        assert_eq!(field(us, key, ty), field(clone, key, ty));
    }
    assert_eq!(field(us, "languageTag", TEXT), Value::Reference(0));
    assert_ne!(field(clone, "languageTag", TEXT), Value::Reference(0));
    let lock = entry(&e, LIST, "sLock", "Ljava/lang/Object;");
    assert!(monitor::unlocked(&e, lock).unwrap());
    assert_eq!(adjusted_default(&mut e).unwrap(), first);
    assert!(monitor::unlocked(&e, lock).unwrap());
    let format = e.java_format_locale().unwrap();
    assert_eq!(entry(&e, LANG, "CANADA_FRENCH", LOCALE), format);
}

#[test]
fn legacy_region_wins_and_default_recalculation_tracks_the_guest_holder() {
    let mut e = engine(&[
        "user.language=zh",
        "user.country=CN",
        "user.region=tw",
        "user.script=Hans",
    ]);
    let first = adjusted_default(&mut e).unwrap();
    assert_eq!(tag(&e, first), "zh-TW");
    let japanese = entry(&e, LANG, "JAPAN", LOCALE);
    store(
        &mut e,
        HOLDER,
        "defaultLocale",
        LOCALE,
        Operand::Reference(japanese),
    )
    .unwrap();
    let later = adjusted_default(&mut e).unwrap();
    assert_ne!(first, later);
    assert_eq!(tag(&e, later), "ja-JP");
    assert_eq!(tag(&e, first), "zh-TW");
}

#[test]
fn unsupported_or_absent_guest_properties_never_fall_back_to_format() {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_java_format_locale("US").unwrap();
    assert!(e.adjusted_default_locale_list().is_err());
    for settings in [
        &["user.language=xx", "user.region=US"][..],
        &["user.language=en", "user.region=US_POSIX"],
        &["user.language=en", "user.extensions=u-ca-japanese"],
    ] {
        let mut e = engine(settings);
        assert!(adjusted_default(&mut e).is_err());
        assert_eq!(entry(&e, LIST, "sDefaultLocaleList", LIST_TYPE), 0);
        assert!(e.java_methods.minikin_locales.is_empty());
    }
}

#[test]
fn minikin_reserves_zero_and_interns_equivalent_tags_in_registration_order() {
    let mut e = engine(&["user.language=en"]);
    let list = e.adjusted_default_locale_list().unwrap();
    let empty = entry(&e, LIST, "sEmptyLocaleList", LIST_TYPE);
    assert_eq!(e.register_minikin_locale_list(empty).unwrap(), 0);
    assert!(e.register_minikin_locale_list(0).is_err());
    let other = e.new_string("en-US").unwrap();
    assert!(e.register_minikin_locale_list(other).is_err());
    for (expected, tags) in [
        (1, &["zh", "zh-CN"][..]),
        (2, &["zh-TW"]),
        (3, &["en", "en-US"]),
        (4, &["en-CA"]),
        (5, &["en-GB"]),
        (6, &["fr-FR", "fr"]),
        (7, &["fr-CA"]),
        (8, &["de", "de-DE"]),
        (9, &["ja-JP", "ja"]),
        (10, &["it", "it-IT"]),
        (11, &["ko", "ko-KR"]),
        (12, &["und"]),
    ] {
        for literal in tags {
            let id = e.new_builtin_locale_list(literal).unwrap();
            assert_eq!(e.register_minikin_locale_list(id).unwrap(), expected);
        }
    }
    assert_eq!(e.register_minikin_locale_list(list).unwrap(), 3);
    let mut fresh = engine(&["user.language=en"]);
    let en = adjusted_default(&mut fresh).unwrap();
    assert_eq!(paint_locale_id(&mut fresh, en).unwrap(), 1);
}
