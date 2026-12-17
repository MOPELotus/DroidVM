//! Android 16 AssetManager2.cpp:1296–1505,1731–1816,1834–1858.
//! Ordered static packages only. Keep the defining style and cookie when
//! inheriting a value, including indices into its package's string pool.
use super::{invalid, ApkError, AssetConfig, DefaultValue, ResourceLocale, StaticAssets};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, PartialEq, Eq)]
pub struct StyleItem {
    pub style: u32,
    pub cookie: u32,
    pub kind: u8,
    pub data: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Style {
    pub spec_flags: u32,
    pub items: BTreeMap<u32, StyleItem>,
}

impl Style {
    /// Lookup after applying this one style to an empty theme. Attribute
    /// aliases are followed even when resource references are left unresolved.
    pub fn attribute(&self, mut key: u32) -> Option<&StyleItem> {
        for _ in 0..=20 {
            let item = self.items.get(&key)?;
            match item.kind {
                0 if item.data != 1 => return None,
                2 => key = item.data,
                _ => return Some(item),
            }
        }
        None
    }
}

impl StaticAssets<'_> {
    /// Resolve the selected style and its ancestry. A missing parent invalidates
    /// the bag, while a repeated parent terminates the chain at the cycle.
    pub fn style(
        &self,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<ResourceLocale>,
    ) -> Result<Option<Style>, ApkError> {
        self.style_config(
            id,
            AssetConfig {
                density,
                sdk,
                locale,
                ui_mode: None,
            },
        )
    }

    pub fn style_config(
        &self,
        mut id: u32,
        config: AssetConfig,
    ) -> Result<Option<Style>, ApkError> {
        let AssetConfig {
            density,
            sdk,
            locale,
            ui_mode,
        } = config;
        let mut visited = HashSet::new();
        let mut style = Style {
            spec_flags: 0,
            items: BTreeMap::new(),
        };
        while visited.insert(id) {
            let (cookie, table) = self.owner(id)?;
            let Some(entry) = table.entry(id) else {
                return Ok(None);
            };
            if entry.type_name != "style" {
                return Ok(None);
            }
            let Some(variant) = table.select_variant(id, density, sdk, locale, ui_mode)? else {
                return Ok(None);
            };
            let DefaultValue::Bag { parent, .. } = variant.value else {
                return Ok(None);
            };
            style.spec_flags |= entry.spec_flags;
            let mut keys = HashSet::new();
            for item in &variant.items {
                if item.key >> 24 == 0 || item.key & 0xff_0000 == 0 || !keys.insert(item.key) {
                    return Err(invalid("重复或无效的样式属性"));
                }
                if matches!(item.kind, 7 | 8) {
                    return Err(invalid("动态样式引用需要包映射"));
                }
                // Walking from child to parent leaves overrides in place.
                style.items.entry(item.key).or_insert(StyleItem {
                    style: id,
                    cookie,
                    kind: item.kind,
                    data: item.data,
                });
            }
            if parent == 0 {
                break;
            }
            id = parent;
        }
        Ok(Some(style))
    }
}
