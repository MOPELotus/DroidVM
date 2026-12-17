//! Android 16 literal attributes shared by manifest components.
use super::{invalid, string, u16_at, u32_at, ApkError, Attributes};
use std::collections::BTreeMap;
pub(super) const ANDROID: &str = "http://schemas.android.com/apk/res/android";
// frameworks/base/core/res/res/values/public-final.xml
pub(super) const IDS: &[(&str, u32)] = &[
    ("name", 0x0101_0003),
    ("enabled", 0x0101_000e),
    ("exported", 0x0101_0010),
    ("process", 0x0101_0011),
    ("multiprocess", 0x0101_0013),
    ("authorities", 0x0101_0018),
    ("initOrder", 0x0101_001a),
    ("value", 0x0101_0024),
    ("resource", 0x0101_0025),
    ("singleUser", 0x0101_03bf),
    ("directBootAware", 0x0101_0505),
    ("splitName", 0x0101_0549),
    ("cantSaveState", 0x0101_056e),
    ("featureFlag", 0x0101_068c),
    ("systemUserOnly", 0x0101_068d),
    ("permission", 0x0101_0006),
    ("readPermission", 0x0101_0007),
    ("writePermission", 0x0101_0008),
    ("grantUriPermissions", 0x0101_001b),
    ("forceUriPermissions", 0x0101_059f),
    ("syncable", 0x0101_0019),
    ("visibleToInstantApps", 0x0101_0531),
    ("minSdkVersion", 0x0101_020c),
    ("targetSdkVersion", 0x0101_0270),
    ("label", 0x0101_0001),
    ("icon", 0x0101_0002),
    ("description", 0x0101_0020),
    ("logo", 0x0101_02be),
    ("banner", 0x0101_03f2),
    ("roundIcon", 0x0101_052c),
    ("attributionTags", 0x0101_0642),
    ("stopWithTask", 0x0101_036a),
    ("isolatedProcess", 0x0101_03a9),
    ("externalService", 0x0101_050e),
    ("useAppZygote", 0x0101_0597),
    ("foregroundServiceType", 0x0101_0599),
    ("allowSharedIsolatedProcess", 0x0101_067d),
];

pub(super) struct Fields<'a> {
    pool: &'a [String],
    pub(super) values: BTreeMap<&'static str, (u8, u32, u32)>,
}

impl<'a> Fields<'a> {
    pub(super) fn read(attrs: &Attributes<'a>) -> Result<Self, ApkError> {
        if attrs.namespace != u32::MAX {
            return Err(invalid("namespaced component manifest element"));
        }
        let mut values = BTreeMap::new();
        attrs.each(|name, id, a| {
            let Some(&(key, resource)) = IDS.iter().find(|&&(k, r)| name == k || id == Some(r))
            else {
                return Ok(());
            };
            let raw = u32_at(a, 8)?;
            if key != name
                || id != Some(resource)
                || string(attrs.pool, u32_at(a, 0)?)? != ANDROID
                || u16_at(a, 12)? != 8
                || a[14] != 0
                || values.insert(key, (a[15], u32_at(a, 16)?, raw)).is_some()
            {
                return Err(invalid(&format!("invalid or duplicate android:{key}")));
            }
            if raw != u32::MAX {
                string(attrs.pool, raw)?;
            }
            if key == "featureFlag" {
                return Err(invalid("unsupported component featureFlag"));
            }
            Ok(())
        })?;
        Ok(Self {
            pool: attrs.pool,
            values,
        })
    }
    pub(super) fn boolean(&self, key: &str, default: bool) -> Result<bool, ApkError> {
        match self.values.get(key) {
            None => Ok(default),
            Some(&(0x12, value, _)) => Ok(value != 0),
            _ => Err(invalid(&format!("expected literal boolean android:{key}"))),
        }
    }
    pub(super) fn text(&self, key: &str, budget: &mut usize) -> Result<String, ApkError> {
        let Some(&(3, index, raw)) = self.values.get(key) else {
            return Err(invalid(&format!("expected literal string android:{key}")));
        };
        let value = string(self.pool, index)?;
        if (!matches!(
            key,
            "value"
                | "process"
                | "permission"
                | "readPermission"
                | "writePermission"
                | "label"
                | "attributionTags"
        ) && value.is_empty())
            || value.contains('\0')
            || (raw != u32::MAX && string(self.pool, raw)? != value)
        {
            return Err(invalid(&format!("invalid component android:{key}")));
        }
        *budget = budget
            .checked_sub(value.len())
            .ok_or_else(|| invalid("component strings exceed limit"))?;
        Ok(value.to_owned())
    }
    // ParsingPackageUtils.java:1657–1690. The absent target falls back
    // to the minimum (default 1), not the build or device SDK.
    pub(super) fn target_sdk(&self) -> Result<u32, ApkError> {
        let level = |name: &str| match self.values.get(name) {
            None => Ok(None),
            Some(&(0x10 | 0x11, value, _)) if (1..=i32::MAX as u32).contains(&value) => {
                Ok(Some(value))
            }
            _ => Err(invalid(&format!("unsupported android:{name}"))),
        };
        Ok(level("targetSdkVersion")?
            .or(level("minSdkVersion")?)
            .unwrap_or(1))
    }

    // ParsedProviderUtils.java:96–117 and ParsedProviderImpl.java:82–93.
    // An explicit empty string clears the permission *after* inheritance.
    pub(super) fn permission(
        &self,
        key: &str,
        fallback: Option<&str>,
        budget: &mut usize,
    ) -> Result<Option<String>, ApkError> {
        let permission = if self.values.contains_key(key) {
            self.text(key, budget)?
        } else if let Some(inherited) = fallback {
            *budget = budget
                .checked_sub(inherited.len())
                .ok_or_else(|| invalid("component strings exceed limit"))?;
            inherited.to_owned()
        } else {
            return Ok(None);
        };
        Ok((!permission.is_empty()).then_some(permission))
    }

    pub(super) fn process(&self, budget: &mut usize) -> Result<Option<String>, ApkError> {
        let process = self
            .values
            .contains_key("process")
            .then(|| self.text("process", budget))
            .transpose()?
            .filter(|p| !p.is_empty());
        if let Some(p) = &process {
            // ComponentParseUtils.java:119–145.
            let part = p.strip_prefix(':').unwrap_or(p);
            if (!p.starts_with(':') && !p.contains('.') && p != "system")
                || part.split('.').any(|s| {
                    !s.starts_with(|c: char| c.is_ascii_alphabetic())
                        || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
            {
                return Err(invalid("invalid component process name"));
            }
        }
        Ok(process)
    }

    pub(super) fn class_name(&self, budget: &mut usize) -> Result<String, ApkError> {
        let name = self.text("name", budget)?;
        if name
            .strip_prefix('.')
            .unwrap_or(&name)
            .split('.')
            .any(str::is_empty)
            || name.contains(['/', ';', '['])
            || name.contains(char::is_whitespace)
        {
            return Err(invalid("invalid component class name"));
        }
        Ok(name)
    }
}

pub(super) fn check_identity(attrs: &Attributes<'_>, package: &str) -> Result<(), ApkError> {
    // FrameworkParsingPackageUtils.java:58–102. Limit this API to regular APKs.
    if package.len() > 223
        || !package.contains('.')
        || package.split('.').any(|part| {
            !part.starts_with(|c: char| c.is_ascii_alphabetic())
                || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return Err(invalid("invalid component package"));
    }
    let mut seen = false;
    attrs.each(|name, id, a| {
        if name == "sharedUserId" || id == Some(0x0101_000b) {
            return Err(invalid(
                "shared UID component startup requires other packages",
            ));
        }
        if name == "split" {
            return Err(invalid("split component startup unsupported"));
        }
        if name == "package" {
            if seen
                || u32_at(a, 0)? != u32::MAX
                || id.unwrap_or_default() != 0
                || u16_at(a, 12)? != 8
                || a[14] != 0
                || a[15] != 3
                || string(attrs.pool, u32_at(a, 16)?)? != package
                || super::text_value(a, attrs.pool)? != package
            {
                return Err(invalid("duplicate or mismatched component package"));
            }
            seen = true;
        }
        Ok(())
    })?;
    if !seen {
        return Err(invalid("missing component package"));
    }
    Ok(())
}
