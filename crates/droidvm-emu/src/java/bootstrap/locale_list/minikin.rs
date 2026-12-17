//! Android 16 Minikin Locale.cpp:33–35, LocaleListCache.cpp:32–103,118–153.
//! The cache starts with the empty vector at ID zero. Only the single
//! built-in tags produced by this VM are accepted. No fonts are consulted.
use super::{language_tags, Engine, Error};

/// For the supported tags, canonicalization has already happened in
/// Locale.toLanguageTag. ICU adds the missing subtags, preserving explicit
/// regions. Android 16 external/cldr/common/supplemental/likelySubtags.xml
/// supplies these language/script/region triples, including `zh_TW`.
fn maximized(tag: &str) -> Result<&'static str, Error> {
    Ok(match tag {
        "en" | "en-US" => "en-Latn-US",
        "en-CA" => "en-Latn-CA",
        "en-GB" => "en-Latn-GB",
        "fr" | "fr-FR" => "fr-Latn-FR",
        "fr-CA" => "fr-Latn-CA",
        "de" | "de-DE" => "de-Latn-DE",
        "it" | "it-IT" => "it-Latn-IT",
        "ja" | "ja-JP" => "ja-Jpan-JP",
        "ko" | "ko-KR" => "ko-Kore-KR",
        "zh" | "zh-CN" => "zh-Hans-CN",
        "zh-TW" => "zh-Hant-TW",
        // Minikin preserves the root locale instead of maximizing it to English.
        "und" => "und",
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported Minikin locale list".into(),
            ))
        }
    })
}

pub(in crate::java) fn paint_locale_id(e: &mut Engine, list: u64) -> Result<u32, Error> {
    let text = language_tags(e, list)?;
    let raw = crate::strings::contents(e, text)?;
    if raw.is_empty() {
        return Ok(0);
    }
    let tag =
        String::from_utf16(&raw).map_err(|_| Error::InvalidJavaString("locale list".into()))?;
    let key = maximized(&tag)?;
    let table = &mut e.java_methods.minikin_locales;
    // At most one entry per supported maximized locale, plus reserved zero.
    let next = table.len() as u32 + 1;
    Ok(*table.entry(key).or_insert(next))
}

impl Engine {
    /// Register a supported guest locale list in this engine's Minikin
    /// cache. IDs are process-local and shared by equivalent locale lists.
    pub fn register_minikin_locale_list(&mut self, list: u64) -> Result<u32, Error> {
        super::paint_locale_id(self, list)
    }
}
