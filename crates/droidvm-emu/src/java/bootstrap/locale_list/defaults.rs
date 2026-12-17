//! Android 16 Locale.java:1001–1009,1097–1101,1161–1205,2819–2821
//! and LocaleList.java:151–152,218–258,524–559.
use super::{classes, single, store, Engine, Error, Operand, Value, LIST, LIST_TYPE, LOCALE, TEXT};
use crate::java::{instances::Construction, monitor, system_methods};
use crate::strings;

const HOLDER: &str = "java/util/Locale$NoImagePreloadHolder";

fn unsupported() -> Error {
    Error::JavaLinkingUnavailable(
        "default locale requires a built-in guest locale without extensions".into(),
    )
}

fn property(e: &mut Engine, key: &str) -> Result<Option<String>, Error> {
    let key = e.intern_utf16_string(&key.encode_utf16().collect::<Vec<_>>())?;
    let id = system_methods::get_property(e, key, 0)?;
    if id == 0 {
        return Ok(None);
    }
    String::from_utf16(&strings::contents(e, id)?)
        .map(Some)
        .map_err(|_| unsupported())
}

// Locale.getDefault() reads this holder, independently of Category.FORMAT.
// JavaPropertyPlan installs Android's user.language and user.region fallbacks.
pub(in crate::java::bootstrap) fn initialize_default(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, "java/util/Locale", e.current_tid)?;
    classes::initialize_engine(e, "java/lang/System", e.current_tid)?;
    if property(e, "user.locale")?.is_some_and(|s| !s.is_empty()) {
        return Err(unsupported());
    }
    let mut tag = property(e, "user.language")?
        .unwrap_or_else(|| "en".into())
        .to_ascii_lowercase();
    let region = if let Some(v) = property(e, "user.region")? {
        v.strip_suffix('_').unwrap_or(&v).to_owned()
    } else {
        for key in ["user.script", "user.variant"] {
            if property(e, key)?.is_some_and(|s| !s.is_empty()) {
                return Err(unsupported());
            }
        }
        property(e, "user.country")?.unwrap_or_default()
    };
    if !tag.bytes().all(|b| b.is_ascii_lowercase())
        || !region.bytes().all(|b| b.is_ascii_alphabetic())
        || property(e, "user.extensions")?.is_some_and(|s| !s.is_empty())
    {
        return Err(unsupported());
    }
    if tag.is_empty() {
        if !region.is_empty() {
            return Err(unsupported());
        }
        tag = "und".into();
    } else if tag == "und" {
        return Err(unsupported());
    }
    if !region.is_empty() {
        tag.push('-');
        tag.push_str(&region.to_ascii_uppercase());
    }
    let (locale, _, _) = single::constant(e, &tag).map_err(|_| unsupported())?;
    store(
        e,
        HOLDER,
        "defaultLocale",
        LOCALE,
        Operand::Reference(locale),
    )
}

fn reference(e: &Engine, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match e.java_methods.classes[owner]
        .fields
        .get(&(name.into(), ty.into()))
    {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}"))),
    }
}

pub(in crate::java) fn language_tags(e: &Engine, list: u64) -> Result<u64, Error> {
    let obj = e
        .java_instances
        .values
        .get(&list)
        .filter(|v| v.class == LIST && v.construction == Construction::Complete)
        .ok_or_else(|| Error::InvalidJavaObject("expected a constructed LocaleList".into()))?;
    match obj
        .fields
        .get(&(LIST.into(), "mStringRepresentation".into(), TEXT.into()))
    {
        Some(&Value::Reference(text)) if strings::is_string(e, text) => Ok(text),
        _ => Err(Error::InvalidJavaField(
            "LocaleList.mStringRepresentation".into(),
        )),
    }
}

pub(in crate::java) fn default_locale(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, HOLDER, e.current_tid)?;
    let id = reference(e, HOLDER, "defaultLocale", LOCALE)?;
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.class == "java/util/Locale" && v.construction == Construction::Complete)
        .map(|_| id)
        .ok_or_else(unsupported)
}

pub(in crate::java) fn adjusted_default(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, LIST, e.current_tid)?;
    let locale = default_locale(e)?;
    let lock = reference(e, LIST, "sLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        // Only the built-in constants can be selected here, so equal
        // locales have the same identity. No LocaleList.setDefault yet.
        if reference(e, LIST, "sLastExplicitlySetLocaleList", LIST_TYPE)? != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "explicit locale list override".into(),
            ));
        }
        if reference(e, LIST, "sLastDefaultLocale", LOCALE)? != locale {
            let list = single::from_default(e, locale)?;
            store(
                e,
                LIST,
                "sLastDefaultLocale",
                LOCALE,
                Operand::Reference(locale),
            )?;
            for name in ["sDefaultLocaleList", "sDefaultAdjustedLocaleList"] {
                store(e, LIST, name, LIST_TYPE, Operand::Reference(list))?;
            }
        }
        Ok(())
    })?;
    monitor::synchronized(e, lock, |e| {
        let list = reference(e, LIST, "sDefaultAdjustedLocaleList", LIST_TYPE)?;
        language_tags(e, list)?;
        Ok(list)
    })
}

impl Engine {
    /// Return the guest's adjusted locale list, using its boot properties.
    /// Only built-in single locales without extensions are supported.
    pub fn adjusted_default_locale_list(&mut self) -> Result<u64, Error> {
        super::adjusted_default(self)
    }
}
