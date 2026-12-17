//! Android 16 AssetManager2.cpp:1174–1252. Fixed package IDs, with
//! the active density used throughout (no initial density override).
use super::{index, invalid, ApkError, DefaultValue, Directory, ResourceLocale, Style};

/// Explicit qualifiers supported by the static asset resolver.
#[derive(Debug, Clone, Copy)]
pub struct AssetConfig {
    pub density: u16,
    pub sdk: u16,
    pub locale: Option<ResourceLocale>,
    /// Java Configuration.uiMode. A supplied zero differs from no input.
    pub ui_mode: Option<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ResourceValue {
    pub id: u32,
    pub density: u16,
    pub kind: u8,
    pub data: u32,
    pub spec_flags: u32,
}

impl ResourceValue {
    pub fn changing_configurations(&self) -> u32 {
        index::java_config(self.spec_flags)
    }
}

impl Directory {
    /// A direct bag has no scalar value. A reference to a bag remains a
    /// reference. Missing entries return None, unsupported formats return Err.
    pub fn resolve(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
    ) -> Result<Option<ResourceValue>, ApkError> {
        Ok(StaticAssets::new(&[self])?
            .resolve(id, density, sdk)?
            .map(|v| v.value))
    }
}

/// Ordered resource tables for static, distinct package IDs only.
/// No split packages, runtime ID assignment, or overlay remapping.
#[derive(Debug)]
pub struct StaticAssets<'a> {
    tables: &'a [&'a Directory],
}

#[derive(Debug)]
pub struct AssetValue<'a> {
    /// One-based Java asset index of the final value.
    pub cookie: u32,
    pub table: &'a Directory,
    pub value: ResourceValue,
}

impl<'a> StaticAssets<'a> {
    pub fn new(tables: &'a [&'a Directory]) -> Result<Self, ApkError> {
        if tables.is_empty() || tables.len() > 255 {
            return Err(invalid("静态资源包数量越界"));
        }
        for (i, table) in tables.iter().enumerate() {
            if table.id == 0
                || tables[..i]
                    .iter()
                    .any(|t| t.id == table.id || t.package == table.package)
            {
                return Err(invalid("静态资源包身份无效或重复"));
            }
        }
        Ok(Self { tables })
    }

    pub(super) fn owner(&self, key: u32) -> Result<(u32, &'a Directory), ApkError> {
        self.tables
            .iter()
            .enumerate()
            .find(|(_, table)| table.id == (key >> 24) as u8)
            .map(|(i, table)| (i as u32 + 1, *table))
            .ok_or_else(|| invalid("跨包资源引用需要外部资源表"))
    }

    /// Follow references across tables, selecting strings from the final owner.
    pub fn resolve(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
    ) -> Result<Option<AssetValue<'a>>, ApkError> {
        self.resolve_config(id, density, sdk, None)
    }

    /// Use an explicit exact locale across the full reference chain.
    pub fn resolve_config(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<super::ResourceLocale>,
    ) -> Result<Option<AssetValue<'a>>, ApkError> {
        self.resolve_from(
            id,
            AssetConfig {
                density,
                sdk,
                locale,
                ui_mode: None,
            },
            None,
        )
    }

    /// Android 16 `android_util_AssetManager.cpp:1458–1480`. A theme value
    /// starts with resource ID and density zero until a reference is followed.
    pub fn resolve_attribute(
        &self,
        style: &Style,
        key: u32,
        resolve_refs: bool,
        config: AssetConfig,
    ) -> Result<Option<AssetValue<'a>>, ApkError> {
        let Some(item) = style.attribute(key) else {
            return Ok(None);
        };
        let (cookie, table) = self.owner(item.style)?;
        if cookie != item.cookie {
            return Err(invalid("样式资源包顺序不匹配"));
        }
        let value = ResourceValue {
            id: 0,
            density: 0,
            kind: item.kind,
            data: item.data,
            spec_flags: style.spec_flags,
        };
        if !resolve_refs || value.kind != 1 || value.data == 0 {
            return Ok(Some(AssetValue {
                cookie,
                table,
                value,
            }));
        }
        self.resolve_from(0, config, Some(value))
    }

    fn resolve_from(
        &self,
        id: u32,
        config: AssetConfig,
        mut initial: Option<ResourceValue>,
    ) -> Result<Option<AssetValue<'a>>, ApkError> {
        let AssetConfig {
            density,
            sdk,
            locale,
            ui_mode,
        } = config;
        let Some(value) = follow(id, |key, indirect| {
            if !indirect && initial.is_some() {
                return Ok(initial.take());
            }
            let (_, table) = self.owner(key)?;
            let Some(entry) = table.entry(key) else {
                return Ok(None);
            };
            let Some(selection) = table
                .select_variant(key, density, sdk, locale, ui_mode)?
                .map(super::Selection::from)
            else {
                return Ok(None);
            };
            let (kind, data) = match selection.value {
                DefaultValue::Bag { .. } if indirect => (1, key),
                DefaultValue::Bag { .. } => return Ok(None),
                DefaultValue::Simple { kind: 7 | 8, .. } => {
                    return Err(invalid("动态资源引用需要包映射"))
                }
                DefaultValue::Simple { kind, data } => (kind, data),
            };
            Ok(Some(ResourceValue {
                id: key,
                density: selection.density,
                kind,
                data,
                spec_flags: entry.spec_flags,
            }))
        })?
        else {
            return Ok(None);
        };
        let (cookie, table) = self.owner(value.id)?;
        Ok(Some(AssetValue {
            cookie,
            table,
            value,
        }))
    }
}

fn follow(
    id: u32,
    mut read: impl FnMut(u32, bool) -> Result<Option<ResourceValue>, ApkError>,
) -> Result<Option<ResourceValue>, ApkError> {
    let Some(mut value) = read(id, false)? else {
        return Ok(None);
    };
    if value.kind != 1 || value.data == 0 {
        return Ok(Some(value));
    }
    let original = value.spec_flags;
    let mut previous = 0;
    // The Android 16 loop tests i == 20 after reading the target. It keeps
    // the preceding target's own flags, not its already combined copy.
    for i in 0..=20 {
        let target = value.data;
        let Some(next) = read(target, true)? else {
            return Ok(None);
        };
        value = next;
        let raw = value.spec_flags;
        value.spec_flags |= previous;
        if value.kind != 1 || value.data == 0 || value.data == target || i == 20 {
            break;
        }
        previous = raw;
    }
    value.spec_flags |= original;
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: u32, data: u32) -> ResourceValue {
        ResourceValue {
            id,
            kind: 1,
            data,
            density: 0,
            spec_flags: 1 << id,
        }
    }
    #[test]
    fn follows_references_with_android_flag_and_iteration_limits() {
        let mut calls = 0;
        let result = follow(1, |id, indirect| {
            assert_eq!(indirect, calls > 0);
            calls += 1;
            Ok(Some(item(id, 3 - id)))
        })
        .unwrap()
        .unwrap();
        assert_eq!((calls, result.id, result.data), (22, 2, 1));
        let last = follow(1, |id, _| Ok(Some(item(id, (id + 1).min(5)))))
            .unwrap()
            .unwrap();
        assert_eq!((last.id, last.data, last.spec_flags), (5, 5, 0x32));
        assert_eq!(last.changing_configurations(), 0x31);
    }

    #[test]
    fn null_and_missing_targets_are_distinct() {
        assert_eq!(
            follow(1, |id, _| Ok(Some(item(id, 0)))).unwrap(),
            Some(item(1, 0))
        );
        assert!(follow(1, |id, _| Ok((id == 1).then(|| item(id, 2))))
            .unwrap()
            .is_none());
        assert!(follow(1, |id, _| if id == 1 {
            Ok(Some(item(id, 2)))
        } else {
            Err(invalid("unsupported"))
        })
        .is_err());
    }
}
