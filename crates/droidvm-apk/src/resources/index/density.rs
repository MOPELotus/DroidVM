//! Android 16 ResourceTypes.cpp:2769–2814,2883–2894,3080–3088.
//! Preserve file order for the implicit/explicit mdpi tie.
use super::{invalid, ApkError, DefaultValue, Directory};
const ANY: u16 = 0xfffe;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Config {
    density: u16,
    sdk: u16,
    minor: u16,
    locale: [u8; 4],
    other: bool,
}

impl Config {
    pub(super) fn parse(bytes: &[u8]) -> Self {
        let read = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        Self {
            density: read(14),
            sdk: read(24),
            minor: read(26),
            locale: [bytes[8], bytes[9], bytes[10], bytes[11]],
            other: bytes
                .iter()
                .enumerate()
                .any(|(i, &b)| b != 0 && !matches!(i,0..=3|8..=11|14..=15|24..=27)),
        }
    }
    fn better(self, old: Self, target: u16) -> bool {
        if self.density == old.density {
            return self.sdk > old.sdk;
        }
        if self.density == ANY || old.density == ANY {
            return self.density == ANY;
        }
        let normalize = |d| if d == 0 { 160 } else { d };
        let new = normalize(self.density);
        let prev = normalize(old.density);
        if new == prev {
            return target >= new;
        }
        if new.min(prev) >= target {
            new < prev
        } else {
            new > prev
        }
    }
}

#[derive(Debug)]
pub(in crate::resources) struct Variant {
    pub(in crate::resources) items: Box<[super::BagItem]>,
    pub(super) config: Config,
    pub(in crate::resources) value: DefaultValue,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    pub density: u16,
    pub sdk: u16,
    pub value: DefaultValue,
}

impl Directory {
    /// Select a raw value for SDK major.minor = sdk.0. Reject other applicable
    /// qualifiers instead of silently falling back. No references are followed.
    pub fn select_density(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
    ) -> Result<Option<Selection>, ApkError> {
        self.select_config(id, density, sdk, None)
    }

    pub(in crate::resources) fn select_config(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<ResourceLocale>,
    ) -> Result<Option<Selection>, ApkError> {
        Ok(self
            .select_variant(id, density, sdk, locale)?
            .map(Selection::from))
    }

    pub(in crate::resources) fn select_variant(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<ResourceLocale>,
    ) -> Result<Option<&Variant>, ApkError> {
        if (id >> 24) as u8 != self.id {
            return Ok(None);
        }
        let Some(slot) = self
            .index
            .tables
            .get(&((id >> 16) as u8))
            .and_then(|v| v.get(usize::from(id as u16)))
        else {
            return Ok(None);
        };
        best_variant(&slot.variants, density, sdk, locale)
    }
}

/// A canonical two-letter language with an optional two-letter region.
/// This deliberately excludes scripts, variants and legacy language aliases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLocale([u8; 4]);

impl ResourceLocale {
    pub fn parse(tag: &str) -> Result<Self, ApkError> {
        let (lang, region) = match tag.as_bytes() {
            [a, b] => ([*a, *b], [0, 0]),
            [a, b, b'-', c, d] if c.is_ascii_uppercase() && d.is_ascii_uppercase() => {
                ([*a, *b], [*c, *d])
            }
            _ => return Err(invalid("需要规范语言或语言地区标签")),
        };
        if !lang.iter().all(u8::is_ascii_lowercase)
            || !matches!(&lang, b"en" | b"fr" | b"de" | b"it" | b"ja" | b"ko" | b"zh")
        {
            return Err(invalid("暂不支持此语言"));
        }
        Ok(Self([lang[0], lang[1], region[0], region[1]]))
    }
}

#[cfg(test)]
fn select(variants: &[Variant], density: u16, sdk: u16) -> Result<Option<Selection>, ApkError> {
    select_config(variants, density, sdk, None)
}

impl From<&Variant> for Selection {
    fn from(v: &Variant) -> Self {
        Self {
            density: v.config.density,
            sdk: v.config.sdk,
            value: v.value,
        }
    }
}

#[cfg(test)]
fn select_config(
    variants: &[Variant],
    density: u16,
    sdk: u16,
    locale: Option<ResourceLocale>,
) -> Result<Option<Selection>, ApkError> {
    Ok(best_variant(variants, density, sdk, locale)?.map(Selection::from))
}

// ResourceTypes.cpp:2512–2615 and 2905–2956. Exact locale outranks
// language-neutral resources. Do not guess CLDR regional fallback.
fn best_variant(
    variants: &[Variant],
    density: u16,
    sdk: u16,
    locale: Option<ResourceLocale>,
) -> Result<Option<&Variant>, ApkError> {
    let active = |c: Config| c.sdk <= sdk && c.minor == 0;
    let mut selected = [0; 4];
    if let Some(ResourceLocale(request)) = locale {
        let mut same_language = false;
        for item in variants {
            let c = item.config;
            if !active(c) || c.locale == [0; 4] {
                continue;
            }
            if c.locale[..2] == [0, 0] {
                return Err(invalid("资源地区缺少语言"));
            }
            if c.locale[..2] != request[..2] {
                continue;
            }
            if c.locale == request {
                selected = request;
            }
            same_language = true;
        }
        if same_language && selected != request {
            return Err(invalid("需要地区或脚本回退"));
        }
    }
    let target = match density {
        0 | ANY => 160,
        d => d,
    };
    let mut best: Option<&Variant> = None;
    for item in variants {
        let c = item.config;
        if !active(c) || (locale.is_some() && c.locale != selected) {
            continue;
        }
        if c.other || (locale.is_none() && c.locale != [0; 4]) {
            return Err(invalid("资源包含密度和 SDK 以外的限定符"));
        }
        if best.is_none_or(|old| c.better(old.config, target)) {
            best = Some(item);
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn variant(density: u16, sdk: u16) -> Variant {
        Variant {
            items: Box::default(),
            config: Config {
                density,
                sdk,
                ..Config::default()
            },
            value: DefaultValue::Simple {
                kind: 0x10,
                data: 42,
            },
        }
    }
    #[test]
    fn locale_priority_and_unknown_regional_fallback_are_explicit() {
        let mut variants = [variant(320, 0), variant(160, 0), variant(480, 37)];
        variants[1].config.locale = *b"zhCN";
        variants[2].config.locale = *b"zhTW";
        let query =
            |tag: &str| select_config(&variants, 320, 36, Some(ResourceLocale::parse(tag)?));
        assert_eq!(query("zh-CN").unwrap().unwrap().density, 160);
        assert_eq!(query("fr-FR").unwrap().unwrap().density, 320);
        assert!(query("zh-TW").is_err());
        assert!(select(&variants, 320, 36).is_err());
        for invalid in ["", "zh-cn", "ZH-CN", "zh-Hant", "x-XX", "en-1a"] {
            assert!(query(invalid).is_err());
        }
    }

    #[test]
    fn density_precedes_version_after_matching() {
        let cases = [
            variant(320, 36),
            variant(480, 30),
            variant(480, 24),
            variant(ANY, 37),
        ];
        for (requested, expected) in [
            (320, 320),
            (321, 480),
            (420, 480),
            (640, 480),
            (0, 320),
            (ANY, 320),
        ] {
            let out = select(&cases, requested, 36).unwrap().unwrap();
            assert_eq!(out.density, expected);
            assert_eq!(out.sdk, if expected == 480 { 30 } else { 36 });
        }
        assert_eq!(select(&cases, 420, 37).unwrap().unwrap().density, ANY);
        assert!(select(&cases, 420, 23).unwrap().is_none());
        assert_eq!(
            select(&[variant(320, 0), variant(65535, 0)], 420, 36)
                .unwrap()
                .unwrap()
                .density,
            65535
        );
    }
    #[test]
    fn mdpi_preserves_order_and_other_qualifiers_fail_closed() {
        for cases in [
            [variant(160, 30), variant(0, 21)],
            [variant(0, 21), variant(160, 30)],
        ] {
            for (target, index) in [(120, 0), (160, 1), (420, 1)] {
                assert_eq!(
                    select(&cases, target, 36).unwrap().unwrap().density,
                    cases[index].config.density
                );
            }
        }
        let mut cases = [variant(0, 0), variant(320, 36)];
        cases[1].config.other = true;
        assert!(select(&cases, 320, 36).is_err());
        assert!(select(&cases, 320, 35).unwrap().is_some());
        cases[1].config.minor = 1;
        assert_eq!(select(&cases, 320, 36).unwrap().unwrap().density, 0);
    }
}
