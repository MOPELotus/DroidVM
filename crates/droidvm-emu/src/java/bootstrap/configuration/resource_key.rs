//! Android 16 ResourcesKey.java:84–97, Configuration.java:1066–1119,2275–2298,
//! LocaleList.java:115–121. The default override shares the immutable empty
//! locale list but owns its window and rectangles.
use super::{classes, Engine, Error, Value, LIST, OWNER, TYPE};
use crate::java::{arrays, bootstrap::display_adjustments, constructors::class_value::construct};

fn hash(e: &Engine, id: u64) -> Result<i32, Error> {
    let fields = &e.java_instances.values[&id].fields;
    let read = |name: &str, ty: &str| {
        fields
            .get(&(OWNER.into(), name.into(), ty.into()))
            .ok_or_else(|| Error::InvalidJavaField(name.into()))
    };
    let integer = |name: &str| match read(name, "I")? {
        Value::Int(n) => Ok(*n),
        _ => Err(Error::InvalidJavaField(name.into())),
    };
    let Value::FloatBits(bits) = read("fontScale", "F")? else {
        return Err(Error::InvalidJavaField("fontScale".into()));
    };
    // Java Float.floatToIntBits canonicalizes every NaN, preserving signed zero.
    let scale = if f32::from_bits(*bits).is_nan() {
        0x7fc0_0000
    } else {
        *bits
    };
    let Value::Reference(list) = read("mLocaleList", LIST)? else {
        return Err(Error::InvalidJavaField("mLocaleList".into()));
    };
    let locale_array = e.java_instances.values.get(list).and_then(|v| {
        v.fields.get(&(
            "android/os/LocaleList".into(),
            "mList".into(),
            "[Ljava/util/Locale;".into(),
        ))
    });
    let Some(Value::Reference(array)) = locale_array else {
        return Err(Error::InvalidJavaField("LocaleList.mList".into()));
    };
    let mut locales = 1_i32;
    for i in 0..arrays::length(e, *array)? {
        let item = arrays::get_reference(e, *array, i as i32)?;
        let obj = e
            .java_instances
            .values
            .get(&item)
            .ok_or_else(|| Error::InvalidJavaObject("missing locale".into()))?;
        let Some(&Value::Int(code)) = obj.fields.get(&(
            "java/util/Locale".into(),
            "hashCodeValue".into(),
            "I".into(),
        )) else {
            return Err(Error::InvalidJavaField("hashCodeValue".into()));
        };
        if code == 0 && !is_root_locale(e, item)? {
            return Err(Error::JavaLinkingUnavailable("uncached locale hash".into()));
        }
        locales = locales.wrapping_mul(31).wrapping_add(code);
    }
    let mut result = 17_i32;
    for n in [scale as i32, integer("mcc")?, integer("mnc")?, locales] {
        result = result.wrapping_mul(31).wrapping_add(n);
    }
    for name in [
        "touchscreen",
        "keyboard",
        "keyboardHidden",
        "hardKeyboardHidden",
        "navigation",
        "navigationHidden",
        "orientation",
        "screenLayout",
        "colorMode",
        "uiMode",
        "screenWidthDp",
        "screenHeightDp",
        "smallestScreenWidthDp",
        "densityDpi",
        "assetsSeq",
        "fontWeightAdjustment",
        "mGrammaticalGender",
    ] {
        result = result.wrapping_mul(31).wrapping_add(integer(name)?);
    }
    Ok(result)
}

fn is_root_locale(e: &Engine, item: u64) -> Result<bool, Error> {
    let fields = &e.java_instances.values[&item].fields;
    let read =
        |key: &str, ty: &str| match fields.get(&("java/util/Locale".into(), key.into(), ty.into()))
        {
            Some(&Value::Reference(id)) => Ok(id),
            _ => Err(Error::InvalidJavaField(key.into())),
        };
    let base = read("baseLocale", "Lsun/util/locale/BaseLocale;")?;
    let ext = read("localeExtensions", "Lsun/util/locale/LocaleExtensions;")?;
    let root = &e.java_methods.classes["java/util/Locale"].fields
        [&("ROOT".into(), "Ljava/util/Locale;".into())];
    let Value::Reference(root) = root else {
        return Err(Error::InvalidJavaField("ROOT".into()));
    };
    Ok(ext == 0
        && base != 0
        && e.java_instances.values.get(root).is_some_and(|o| {
            o.fields.get(&(
                "java/util/Locale".into(),
                "baseLocale".into(),
                "Lsun/util/locale/BaseLocale;".into(),
            )) == Some(&Value::Reference(base))
        }))
}

fn localized(e: &Engine, id: u64) -> Result<(u64, u64, i32), Error> {
    let get = |name: &str, ty: &str| match e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            o.class == OWNER && o.construction == crate::java::instances::Construction::Complete
        })
        .and_then(|o| o.fields.get(&(OWNER.into(), name.into(), ty.into())))
    {
        Some(Value::Reference(v)) => Ok(*v),
        _ => Err(Error::InvalidJavaField(name.into())),
    };
    super::super::locale_list::single::checked_locale(
        e,
        get("mLocaleList", LIST)?,
        get("locale", "Ljava/util/Locale;")?,
    )
}
pub(in crate::java) fn locale_tag(e: &Engine, id: u64) -> Result<u64, Error> {
    localized(e, id).map(|(tag, _, _)| tag)
}

impl Engine {
    /// Copy a single built-in localized configuration with a fresh window and Locale.
    pub fn copy_localized_resource_configuration(&mut self, src: u64) -> Result<u64, Error> {
        let (text, base, hash) = localized(self, src)?;
        let item = super::super::locale::from_base(self, base)?;
        super::assign(
            self,
            item,
            "java/util/Locale",
            "languageTag",
            "Ljava/lang/String;",
            Value::Reference(text),
        )?;
        super::assign(
            self,
            item,
            "java/util/Locale",
            "hashCodeValue",
            "I",
            Value::Int(hash),
        )?;
        construct(self, &[OWNER], |e, dst, owner| {
            display_adjustments::copy_with_locale(e, src, dst, owner, Some(item))
        })
    }

    /// Fresh default configuration with one explicit built-in locale.
    /// All supported non-root constants use left-to-right scripts.
    pub fn new_localized_resource_configuration(
        &mut self,
        tag: &str,
        force_rtl: bool,
    ) -> Result<(u64, i32), Error> {
        use super::{assign, new_default};
        let list = self.new_builtin_locale_list(tag)?;
        let Value::Reference(array) = self.java_instances.values[&list].fields[&(
            "android/os/LocaleList".into(),
            "mList".into(),
            "[Ljava/util/Locale;".into(),
        )] else {
            return Err(Error::InvalidJavaField("mList".into()));
        };
        let first = arrays::get_reference(self, array, 0)?;
        let id = new_default(self, OWNER, TYPE)?;
        assign(
            self,
            id,
            OWNER,
            "fontScale",
            "F",
            Value::FloatBits(1.0_f32.to_bits()),
        )?;
        assign(self, id, OWNER, "mLocaleList", LIST, Value::Reference(list))?;
        assign(
            self,
            id,
            OWNER,
            "locale",
            "Ljava/util/Locale;",
            Value::Reference(first),
        )?;
        // Configuration.java:2360–2369,2419–2425. Fresh layout is undefined.
        assign(
            self,
            id,
            OWNER,
            "screenLayout",
            "I",
            Value::Int(if force_rtl { 0x80 } else { 0x40 }),
        )?;
        Ok((id, hash(self, id)?))
    }

    /// Copy `Configuration.EMPTY` for a resource key with no override and
    /// compute the copy's Java hash at construction time.
    pub fn new_empty_resource_configuration(&mut self) -> Result<(u64, i32), Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let Value::Reference(empty) =
            self.java_methods.classes[OWNER].fields[&("EMPTY".into(), TYPE.into())]
        else {
            return Err(Error::InvalidJavaField("Configuration.EMPTY".into()));
        };
        let copy = construct(self, &[OWNER], |e, dst, owner| {
            display_adjustments::copy_fields(e, empty, dst, owner)
        })?;
        Ok((copy, hash(self, copy)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::constructors::assign;

    fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let obj = &e.java_instances.values[&id];
        let Value::Reference(value) = obj.fields[&(obj.class.clone(), name.into(), ty.into())]
        else {
            panic!("{name}")
        };
        assert_ne!(value, 0);
        value
    }
    #[test]
    fn localized_copy_shares_list_but_owns_locale_and_window() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let (src, code) = e
            .new_localized_resource_configuration("zh-CN", false)
            .unwrap();
        let dst = e.copy_localized_resource_configuration(src).unwrap();
        assert_eq!(hash(&e, dst).unwrap(), code);
        assert_eq!(
            reference(&e, src, "mLocaleList", LIST),
            reference(&e, dst, "mLocaleList", LIST)
        );
        for (key, ty) in [
            ("windowConfiguration", "Landroid/app/WindowConfiguration;"),
            ("locale", "Ljava/util/Locale;"),
        ] {
            assert_ne!(reference(&e, src, key, ty), reference(&e, dst, key, ty));
        }
        assert_eq!(locale_tag(&e, src).unwrap(), locale_tag(&e, dst).unwrap());
        let (other, _) = e
            .new_localized_resource_configuration("en-GB", false)
            .unwrap();
        let ty = "Ljava/util/Locale;";
        let wrong = reference(&e, other, "locale", ty);
        super::super::assign(&mut e, dst, OWNER, "locale", ty, Value::Reference(wrong)).unwrap();
        assert!(e.copy_localized_resource_configuration(dst).is_err());
        assert!(locale_tag(&e, dst).is_err());
    }

    #[test]
    fn default_override_has_independent_window_and_rectangles() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let (first, code) = e.new_empty_resource_configuration().unwrap();
        assert_eq!(code, 863_192_718);
        let Value::Reference(empty) =
            e.java_methods.classes[OWNER].fields[&("EMPTY".into(), TYPE.into())]
        else {
            panic!()
        };
        let (second, other) = e.new_empty_resource_configuration().unwrap();
        assert_eq!(code, other);
        let list = reference(&e, empty, "mLocaleList", LIST);
        let mut fresh = std::collections::HashSet::new();
        for id in [empty, first, second] {
            assert!(fresh.insert(id));
            assert_eq!(reference(&e, id, "mLocaleList", LIST), list);
            let window = reference(&e, id, "windowConfiguration", super::super::WINDOW);
            assert!(fresh.insert(window));
            for field in ["mBounds", "mMaxBounds"] {
                assert!(fresh.insert(reference(&e, window, field, "Landroid/graphics/Rect;")));
            }
        }
    }

    #[test]
    fn explicit_locale_selects_first_clone_direction_and_java_hash() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        for (tag, rtl, expected) in [
            ("zh-CN", false, 1_368_104_393),
            ("zh-CN", true, 1_676_141_961),
            ("en-US", false, -505_541_833),
        ] {
            let (config, code) = e.new_localized_resource_configuration(tag, rtl).unwrap();
            assert_eq!(code, expected);
            let list = reference(&e, config, "mLocaleList", LIST);
            let array = reference(&e, list, "mList", "[Ljava/util/Locale;");
            assert_eq!(
                reference(&e, config, "locale", "Ljava/util/Locale;"),
                arrays::get_reference(&e, array, 0).unwrap()
            );
        }
        assert!(e.new_localized_resource_configuration("und", false).is_ok());
        assert_eq!(e.new_empty_resource_configuration().unwrap().1, 863_192_718);
    }

    #[test]
    fn copy_uses_actual_values_and_hash_omits_sequence_and_window() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let Value::Reference(empty) =
            e.java_methods.classes[OWNER].fields[&("EMPTY".into(), TYPE.into())]
        else {
            panic!()
        };
        assign(
            &mut e,
            empty,
            OWNER,
            "fontScale",
            "F",
            Value::FloatBits(0xff80_1234),
        )
        .unwrap();
        assert_eq!(
            e.new_empty_resource_configuration().unwrap().1,
            1_395_869_326
        );
        assign(
            &mut e,
            empty,
            OWNER,
            "fontScale",
            "F",
            Value::FloatBits(1.25_f32.to_bits()),
        )
        .unwrap();
        for (key, n) in [
            ("mcc", 460),
            ("mnc", 1),
            ("screenWidthDp", 720),
            ("assetsSeq", 3),
            ("seq", 42),
        ] {
            assign(&mut e, empty, OWNER, key, "I", Value::Int(n)).unwrap();
        }
        let window = reference(&e, empty, "windowConfiguration", super::super::WINDOW);
        let bounds = reference(&e, window, "mBounds", "Landroid/graphics/Rect;");
        assign(
            &mut e,
            bounds,
            "android/graphics/Rect",
            "left",
            "I",
            Value::Int(23),
        )
        .unwrap();
        let (copy, code) = e.new_empty_resource_configuration().unwrap();
        assert_eq!(code, 789_679_382);
        let copied_window = reference(&e, copy, "windowConfiguration", super::super::WINDOW);
        let copied_bounds = reference(&e, copied_window, "mBounds", "Landroid/graphics/Rect;");
        assert_ne!(bounds, copied_bounds);
        assert_eq!(
            e.java_instances.values[&copied_bounds].fields
                [&("android/graphics/Rect".into(), "left".into(), "I".into())],
            Value::Int(23)
        );
        assert_eq!(
            e.java_instances.values[&copy].fields[&(OWNER.into(), "seq".into(), "I".into())],
            Value::Int(42)
        );
    }
}
