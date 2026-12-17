//! Android 16 LocaleList.java:183–208, Locale.java:1789–1844,2770–2781.
//! Only canonical tags for the VM's built-in constants, without extensions.
use super::{
    arrays, assign, classes, construct, locale, Engine, Error, Value, ARRAY, LIST, LOCALE, TEXT,
};
use crate::java::monitor;
const OWNER: &str = "java/util/Locale";
const BASE: &str = "sun/util/locale/BaseLocale";

fn invalid() -> Error {
    Error::InvalidJavaObject("unsupported built-in locale".into())
}

fn describe(e: &Engine, id: u64) -> Result<(String, u64, i32), Error> {
    let object = &e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            o.class == OWNER && o.construction == crate::java::instances::Construction::Complete
        })
        .ok_or_else(invalid)?
        .fields;
    let Value::Reference(base) = object[&(
        OWNER.into(),
        "baseLocale".into(),
        "Lsun/util/locale/BaseLocale;".into(),
    )] else {
        return Err(invalid());
    };
    let fields = &e
        .java_instances
        .values
        .get(&base)
        .filter(|o| {
            o.class == BASE && o.construction == crate::java::instances::Construction::Complete
        })
        .ok_or_else(invalid)?
        .fields;
    let read = |name: &str| {
        let Value::Reference(text) = fields[&(BASE.into(), name.into(), TEXT.into())] else {
            return Err(invalid());
        };
        String::from_utf16(&crate::strings::contents(e, text)?).map_err(|_| invalid())
    };
    let mut canonical = read("language")?;
    if canonical.is_empty() {
        canonical.push_str("und");
    }
    let region = read("region")?;
    if !region.is_empty() {
        canonical.push('-');
        canonical.push_str(&region);
    }
    let Value::Int(hash) = fields[&(BASE.into(), "hash".into(), "I".into())] else {
        return Err(invalid());
    };
    Ok((canonical, base, hash))
}

pub(super) fn constant(e: &Engine, tag: &str) -> Result<(u64, u64, i32), Error> {
    for name in locale::NAMES {
        let Value::Reference(id) =
            e.java_methods.classes[OWNER].fields[&(name.into(), LOCALE.into())]
        else {
            return Err(invalid());
        };
        let (canonical, base, hash) = describe(e, id)?;
        if tag == canonical {
            return Ok((id, base, hash));
        }
    }
    Err(invalid())
}

// Configuration.setTo and updateFrom clone Locale while retaining LocaleList.
// This model accepts only an explicit single built-in tag with no extensions.
pub(in crate::java::bootstrap) fn checked_locale(
    e: &Engine,
    list: u64,
    current: u64,
) -> Result<(u64, u64, i32), Error> {
    let read = |id, owner: &str, name: &str, ty: &str| {
        e.java_instances
            .values
            .get(&id)
            .filter(|obj| {
                obj.class == owner
                    && obj.construction == crate::java::instances::Construction::Complete
            })
            .and_then(|obj| obj.fields.get(&(owner.into(), name.into(), ty.into())))
            .ok_or_else(invalid)
    };
    let &Value::Reference(array) = read(list, LIST, "mList", ARRAY)? else {
        return Err(invalid());
    };
    if arrays::length(e, array)? != 1 {
        return Err(Error::JavaLinkingUnavailable(
            "expected one resource locale".into(),
        ));
    }
    let first = arrays::get_reference(e, array, 0)?;
    let &Value::Reference(text) = read(first, OWNER, "languageTag", TEXT)? else {
        return Err(invalid());
    };
    let tag = String::from_utf16(&crate::strings::contents(e, text)?).map_err(|_| invalid())?;
    let (_, base, hash) = constant(e, &tag)?;
    for id in [current, first] {
        if read(id, OWNER, "baseLocale", "Lsun/util/locale/BaseLocale;")? != &Value::Reference(base)
            || read(
                id,
                OWNER,
                "localeExtensions",
                "Lsun/util/locale/LocaleExtensions;",
            )? != &Value::Reference(0)
            || read(id, OWNER, "hashCodeValue", "I")? != &Value::Int(hash)
        {
            return Err(invalid());
        }
        let &Value::Reference(cached) = read(id, OWNER, "languageTag", TEXT)? else {
            return Err(invalid());
        };
        if !crate::strings::contents(e, cached)?
            .iter()
            .copied()
            .eq(tag.encode_utf16())
        {
            return Err(invalid());
        }
    }
    Ok((text, base, hash))
}

impl Engine {
    /// Build an explicit single-locale list without changing global defaults.
    pub fn new_builtin_locale_list(&mut self, tag: &str) -> Result<u64, Error> {
        classes::initialize_engine(self, LIST, self.current_tid)?;
        let (original, base, hash) = constant(self, tag)?;
        make(self, tag, original, base, hash)
    }
}

// LocaleList.java:218–258 clones the top locale without the varargs
// constructor's HashSet.add(). Preserve its current cached hash.
pub(super) fn from_default(e: &mut Engine, original: u64) -> Result<u64, Error> {
    let (tag, base, _) = describe(e, original)?;
    if constant(e, &tag)?.0 != original {
        return Err(invalid());
    }
    let Value::Int(hash) = e.java_instances.values[&original].fields
        [&(OWNER.into(), "hashCodeValue".into(), "I".into())]
    else {
        return Err(invalid());
    };
    make(e, &tag, original, base, hash)
}

fn make(e: &mut Engine, tag: &str, original: u64, base: u64, hash: i32) -> Result<u64, Error> {
    let language_key = (OWNER.into(), "languageTag".into(), TEXT.into());
    let Value::Reference(cached) = e.java_instances.values[&original].fields[&language_key] else {
        return Err(invalid());
    };
    construct(e, &[LIST], |e, id, c| {
        let item = locale::from_base(e, base)?;
        let text = if cached == 0 {
            let text = e.new_string(tag)?;
            monitor::synchronized(e, item, |e| {
                assign(e, item, OWNER, "languageTag", TEXT, Value::Reference(text))
            })?;
            text
        } else {
            assign(
                e,
                item,
                OWNER,
                "languageTag",
                TEXT,
                Value::Reference(cached),
            )?;
            cached
        };
        assign(e, item, OWNER, "hashCodeValue", "I", Value::Int(hash))?;
        let array = arrays::allocate(e, LIST, ARRAY, 1)?;
        arrays::put_reference(e, array, 0, item)?;
        assign(e, id, c, "mList", ARRAY, Value::Reference(array))?;
        let repr = e.new_utf16_string(&crate::strings::contents(e, text)?)?;
        assign(
            e,
            id,
            c,
            "mStringRepresentation",
            TEXT,
            Value::Reference(repr),
        )
    })
}

#[test]
fn locale_clones_share_only_base_data_and_do_not_select_process_defaults() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    for tag in ["zh-CN", "en-US", "fr-CA", "ja", "und"] {
        let id = e.new_builtin_locale_list(tag).unwrap();
        let (original, base, hash) = constant(&e, tag).unwrap();
        let field = |id, owner: &str, key: &str, ty: &str| {
            e.java_instances.values[&id].fields[&(owner.into(), key.into(), ty.into())].clone()
        };
        let Value::Reference(array) = field(id, LIST, "mList", ARRAY) else {
            panic!()
        };
        let clone = arrays::get_reference(&e, array, 0).unwrap();
        assert_ne!(clone, original);
        assert_eq!(
            field(clone, OWNER, "baseLocale", "Lsun/util/locale/BaseLocale;"),
            Value::Reference(base)
        );
        assert_eq!(field(clone, OWNER, "hashCodeValue", "I"), Value::Int(hash));
        let Value::Reference(text) = field(id, LIST, "mStringRepresentation", TEXT) else {
            panic!()
        };
        assert!(crate::strings::contents(&e, text)
            .unwrap()
            .iter()
            .copied()
            .eq(tag.encode_utf16()));
        assert_ne!(
            field(clone, OWNER, "languageTag", TEXT),
            Value::Reference(text)
        );
    }
    for tag in ["zh-cn", "en-Latn-US", "de-AT", ""] {
        assert!(e.new_builtin_locale_list(tag).is_err());
    }
    assert_eq!(
        e.java_methods.classes[LIST].fields
            [&("sDefaultLocaleList".into(), super::LIST_TYPE.into())],
        Value::Reference(0)
    );
}
