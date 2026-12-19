//! ResourceTypes.h:1448–1640. Dense and sparse type indices.
//! Duplicate configurations are rejected before selecting a value.
mod compact;
mod density;
mod offsets;
use super::{invalid, take, word, ApkError, Chunk, Directory};
pub(super) use density::Variant;
pub use density::{ResourceLocale, Selection};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultValue {
    Simple { kind: u8, data: u32 },
    Bag { parent: u32, count: u32 },
}

#[derive(Debug)]
pub(super) struct BagItem {
    pub(super) key: u32,
    pub(super) kind: u8,
    pub(super) data: u32,
}

#[derive(Debug)]
pub struct Entry<'a> {
    pub type_name: &'a str,
    pub key: &'a str,
    /// Raw `ResTable_typeSpec` mask across all configurations.
    pub spec_flags: u32,
    pub default: Option<DefaultValue>,
}

#[derive(Default, Debug)]
struct Slot {
    key: Option<u32>,
    spec_flags: u32,
    variants: Vec<density::Variant>,
    default: Option<DefaultValue>,
}

#[derive(Default, Debug)]
pub(super) struct Index {
    tables: BTreeMap<u8, Vec<Slot>>,
    blocks: usize,
    count: usize,
}

impl Entry<'_> {
    /// Android 16 ActivityInfo.activityInfoConfigNativeToJava applied to
    /// this entry alone. Reference chains must combine their masks first.
    pub fn changing_configurations(&self) -> u32 {
        java_config(self.spec_flags)
    }
}

// Configuration.NATIVE_CONFIG_* in ActivityInfo.CONFIG_NATIVE_BITS order.
// SDK version, public/staged flags and unlisted bits are intentionally absent.
pub(super) fn java_config(native: u32) -> u32 {
    const BITS: [u32; 16] = [
        0x2, 0x1, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x800, 0x1000, 0x200, 0x2000, 0x100, 0x4000,
        0x10000, 0x20000,
    ];
    BITS.iter().enumerate().fold(0, |out, (i, bit)| {
        if native & bit != 0 {
            out | (1 << i)
        } else {
            out
        }
    })
}

impl Directory {
    pub(super) fn merge_framework(
        &mut self,
        index: Index,
        types: &[String],
        keys: Vec<String>,
    ) -> Result<(), ApkError> {
        if types.len() > 255
            || self.keys.len() + keys.len() > 1_000_000
            || self
                .index
                .tables
                .values()
                .chain(index.tables.values())
                .map(Vec::len)
                .sum::<usize>()
                > 1_000_000
        {
            return Err(invalid("框架资源目录过大"));
        }
        if types.len() > self.types.len() {
            self.types.resize(types.len(), String::new());
        }
        for (ty, mut slots) in index.tables {
            let n = usize::from(ty) - 1;
            if self.index.tables.contains_key(&ty) {
                return Err(invalid("框架资源类型重复"));
            }
            self.types[n].clone_from(&types[n]);
            for slot in &mut slots {
                if let Some(key) = &mut slot.key {
                    *key += self.keys.len() as u32;
                }
            }
            self.index.tables.insert(ty, slots);
        }
        self.keys.extend(keys);
        self.index.count += index.count;
        self.index.blocks += index.blocks;
        (self.type_specs, self.type_blocks) = self.index.counts();
        Ok(())
    }
    pub fn entry_count(&self) -> usize {
        self.index.count
    }

    /// Return only the unqualified value, without following references or
    /// applying device-specific configuration preferences.
    pub fn entry(&self, id: u32) -> Option<Entry<'_>> {
        if (id >> 24) as u8 != self.id {
            return None;
        }
        let ty = (id >> 16) as u8;
        let slot = self.index.tables.get(&ty)?.get(usize::from(id as u16))?;
        Some(Entry {
            type_name: self.types.get(usize::from(ty) - 1)?,
            key: self.keys.get(slot.key? as usize)?,
            spec_flags: slot.spec_flags,
            default: slot.default,
        })
    }
}

impl Index {
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.tables.len(), self.blocks)
    }
    pub(super) fn read(
        data: &[u8],
        types: usize,
        keys: usize,
        strings: usize,
    ) -> Result<Self, ApkError> {
        let index = Self::read_framework(data, types, keys, strings)?;
        // Android 16 LoadedArsc.cpp:251–316,567–585. A type spec spans
        // the ID range. AAPT2 may omit an entry from every configuration
        // without renumbering later resources. Keep its slot unpopulated.
        if index
            .tables
            .values()
            .any(|slots| slots.iter().all(|s| s.key.is_none()))
        {
            return Err(invalid("应用资源类型没有已定义的条目"));
        }
        Ok(index)
    }
    pub(super) fn read_framework(
        mut data: &[u8],
        types: usize,
        keys: usize,
        strings: usize,
    ) -> Result<Self, ApkError> {
        let mut index = Self::default();
        let mut configs = HashSet::new();
        let mut counts = BTreeMap::new();
        while !data.is_empty() {
            let c = take(&mut data)?;
            let header = word(c.data, 8)?;
            let ty = header as u8;
            if (c.kind == 0x202 && header & 0xff00 != 0) || (c.kind == 0x201 && header >> 16 != 0) {
                return Err(invalid("不支持的类型标记"));
            }
            let count = word(c.data, 12)? as usize;
            if ty == 0 || usize::from(ty) > types || !(1..=65536).contains(&count) {
                return Err(invalid("类型编号或条目数量越界"));
            }
            match c.kind {
                0x202 if c.header == 16 && c.data.len() == 16 + 4 * count => {
                    index.count += count;
                    if index.count > 1_000_000 || index.tables.contains_key(&ty) {
                        return Err(invalid("重复或过大的类型规范"));
                    }
                    let mut slots = Vec::with_capacity(count);
                    for i in 0..count {
                        slots.push(Slot {
                            spec_flags: word(c.data, 16 + 4 * i)?,
                            ..Slot::default()
                        });
                    }
                    index.tables.insert(ty, slots);
                    counts.insert(ty, (header >> 16, 0u32));
                }
                0x201 if c.header == 84 && word(c.data, 20)? == 64 => {
                    let slots = index
                        .tables
                        .get_mut(&ty)
                        .ok_or_else(|| invalid("类型缺少规范"))?;
                    if index.blocks >= 65536 || !configs.insert((ty, &c.data[20..84])) {
                        return Err(invalid("重复配置或类型长度不一致"));
                    }
                    block(&c, slots, keys, strings)?;
                    counts
                        .get_mut(&ty)
                        .ok_or_else(|| invalid("类型缺少计数"))?
                        .1 += 1;
                    index.blocks += 1;
                }
                _ => return Err(invalid("不支持的类型块")),
            }
        }
        if counts
            .values()
            .any(|&(declared, actual)| declared != 0 && declared != actual)
        {
            return Err(invalid("类型配置数量不一致"));
        }
        index.count = index
            .tables
            .values()
            .flatten()
            .filter(|s| s.key.is_some())
            .count();
        if index.count == 0 {
            return Err(invalid("资源表存在未定义的条目"));
        }
        Ok(index)
    }
}

fn block(c: &Chunk<'_>, slots: &mut [Slot], keys: usize, strings: usize) -> Result<(), ApkError> {
    let start = word(c.data, 16)? as usize;
    let entries = offsets::read(c, slots.len())?;
    let config = density::Config::parse(&c.data[20..84]);
    let mut cursor = &c.data[start..];
    for (i, offset) in entries {
        let slot = &mut slots[i];
        if offset != c.data.len() - start - cursor.len() {
            return Err(invalid("非连续或重叠的条目"));
        }
        let (key, value, len, items) = if let Some((key, value)) = compact::decode(cursor, strings)?
        {
            (key, value, 8, Box::default())
        } else {
            let (value, len, items) = decode(cursor, strings)?;
            (word(cursor, 4)?, value, len, items)
        };
        if key as usize >= keys || slot.key.is_some_and(|other| other != key) {
            return Err(invalid("跨配置键名不一致或越界"));
        }
        slot.key = Some(key);
        slot.variants.push(Variant {
            items,
            config,
            value,
        });
        if config == density::Config::default() {
            slot.default = Some(value);
        }
        cursor = &cursor[len..];
    }
    if !cursor.is_empty() {
        return Err(invalid("条目尾部多余数据"));
    }
    Ok(())
}

fn decode(b: &[u8], strings: usize) -> Result<(DefaultValue, usize, Box<[BagItem]>), ApkError> {
    let header = word(b, 0)?;
    let size = usize::from(header as u16);
    let flags = header >> 16;
    if flags & !7 != 0 {
        return Err(invalid("不支持的紧凑条目或标志"));
    }
    match (size, flags & 1) {
        (8, 0) => Ok((
            value(b.get(8..).ok_or_else(|| invalid("缺少值"))?, strings)?,
            16,
            Box::default(),
        )),
        (16, 1) => {
            let parent = word(b, 8)?;
            let count = word(b, 12)?;
            if count as usize > (b.len() - 16) / 12 {
                return Err(invalid("映射条目截断"));
            }
            let end = 16 + count as usize * 12;
            let mut items = Vec::with_capacity(count as usize);
            for pair in b[16..end].chunks_exact(12) {
                let (kind, data) = scalar(&pair[4..], strings)?;
                items.push(BagItem {
                    key: word(pair, 0)?,
                    kind,
                    data,
                });
            }
            Ok((
                DefaultValue::Bag { parent, count },
                end,
                items.into_boxed_slice(),
            ))
        }
        _ => Err(invalid("条目头无效")),
    }
}

fn value(b: &[u8], strings: usize) -> Result<DefaultValue, ApkError> {
    let (kind, data) = scalar(b, strings)?;
    Ok(DefaultValue::Simple { kind, data })
}
fn scalar(b: &[u8], strings: usize) -> Result<(u8, u32), ApkError> {
    let header = word(b, 0)?;
    let kind = (header >> 24) as u8;
    let data = word(b, 4)?;
    if header & 0x00ff_ffff != 8
        || !matches!(kind,0..=8|0x10..=0x12|0x1c..=0x1f)
        || (kind == 3 && data as usize >= strings)
    {
        return Err(invalid("值类型、长度或字符串编号无效"));
    }
    Ok((kind, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn set(b: &mut [u8], i: usize, v: u32) {
        b[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    #[test]
    fn native_config_masks_follow_android_activity_info_order() {
        assert_eq!(java_config(1), 2);
        assert_eq!(java_config(2), 1);
        assert_eq!(java_config(0x4100), 0x3000);
        assert_eq!(java_config(0x30000), 0xc000);
        assert_eq!(java_config(0xc000_8400), 0);
        assert_eq!(java_config(u32::MAX), 0xffff);
    }

    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 20 + 104];
        for (at, n) in [
            (0, 0x0010_0202),
            (4, 20),
            (8, 1),
            (12, 1),
            (20, 0x0054_0201),
            (24, 104),
            (28, 1),
            (32, 1),
            (36, 88),
            (40, 64),
            (108, 8),
            (116, 0x0300_0008),
        ] {
            set(&mut data, at, n);
        }
        data
    }

    fn single_asset(id: u8, name: &str, reference: Option<u32>) -> Directory {
        let mut data = fixture();
        if let Some(target) = reference {
            set(&mut data, 16, 0x100);
            set(&mut data, 116, 0x0100_0008);
            set(&mut data, 120, target);
        } else {
            set(&mut data, 16, 0x200);
        }
        Directory {
            package: name.into(),
            id,
            strings: vec![name.into()],
            styled: vec![false],
            types: vec!["string".into()],
            keys: vec!["title".into()],
            type_specs: 1,
            type_blocks: 1,
            index: Index::read(&data, 1, 1, 1).unwrap(),
        }
    }

    fn style_table(id: u8, package: &str, parent: u32, items: &[(u32, u8, u32)]) -> Directory {
        let mut table = single_asset(id, package, None);
        table.types[0] = "style".into();
        let mut raw = fixture();
        set(&mut raw, 16, u32::from(id));
        set(&mut raw, 108, 0x0001_0010);
        set(&mut raw, 116, parent);
        set(&mut raw, 120, items.len() as u32);
        for &(key, kind, data) in items {
            raw.extend(key.to_le_bytes());
            raw.extend([8, 0, 0, kind]);
            raw.extend(data.to_le_bytes());
        }
        let len = raw.len() as u32 - 20;
        set(&mut raw, 24, len);
        table.index = Index::read(&raw, 1, 1, 1).unwrap();
        table
    }

    #[test]
    fn manifest_references_must_match_their_own_package_and_type() {
        use crate::resources::{ApplicationResources, FrameworkTable};
        let app = single_asset(0x7f, "app", None);
        let system = FrameworkTable {
            directory: style_table(1, "android", 0, &[]),
            aliases: std::collections::BTreeMap::new(),
        };
        let refs = ApplicationResources {
            theme: 0x0101_0000,
            label: 0x7f01_0000,
            ..Default::default()
        };
        refs.validate(Some(&app), Some(&system)).unwrap();
        assert!(refs.validate(Some(&app), None).is_err());
        assert!(refs.validate(None, Some(&system)).is_err());
        let framework_only = ApplicationResources { label: 0, ..refs };
        framework_only.validate(None, Some(&system)).unwrap();
        assert!(framework_only
            .validate(Some(&system.directory), Some(&system))
            .is_err());
        let local_only = ApplicationResources { theme: 0, ..refs };
        local_only.validate(Some(&app), None).unwrap();
        for theme in [0x0101_0001, 0x7f01_0000, 0x0201_0000] {
            let bad = ApplicationResources { theme, ..refs };
            assert!(bad.validate(Some(&app), Some(&system)).is_err());
        }
        let wrong = FrameworkTable {
            directory: single_asset(1, "android", None),
            aliases: std::collections::BTreeMap::new(),
        };
        assert!(refs.validate(Some(&app), Some(&wrong)).is_err());
    }

    #[test]
    fn style_merges_parents_and_follows_aliases_without_losing_asset_identity() {
        use crate::resources::{StaticAssets, StyleItem};
        const A: u32 = 0x0102_0001;
        const B: u32 = 0x0102_0002;
        const C: u32 = 0x0102_0003;
        const D: u32 = 0x0102_0004;
        let system = style_table(
            1,
            "android",
            0,
            &[(A, 3, 0), (B, 2, A), (C, 0x10, 10), (D, 1, A)],
        );
        let app = style_table(0x7f, "app", 0x0101_0000, &[(D, 0, 0), (C, 0, 1)]);
        let tables = [&system, &app];
        let assets = StaticAssets::new(&tables).unwrap();
        let style = assets.style(0x7f01_0000, 420, 36, None).unwrap().unwrap();
        assert_eq!(style.spec_flags, 0x7f);
        assert_eq!(
            style.attribute(B),
            Some(&StyleItem {
                cookie: 1,
                style: 0x0101_0000,
                kind: 3,
                data: 0
            })
        );
        assert_eq!(
            style.attribute(C),
            Some(&StyleItem {
                cookie: 2,
                style: 0x7f01_0000,
                kind: 0,
                data: 1
            })
        );
        assert_eq!(style.attribute(D), None);
        assert_eq!(style.attribute(0x0102_0005), None);
    }

    #[test]
    fn style_distinguishes_cycles_missing_ancestors_and_invalid_data() {
        use crate::resources::StaticAssets;
        const ID: u32 = 0x7f01_0000;
        const KEY: u32 = 0x0101_0001;
        let read = |parent, items: &[(u32, u8, u32)]| {
            let app = style_table(0x7f, "app", parent, items);
            StaticAssets::new(&[&app]).unwrap().style(ID, 420, 36, None)
        };
        let cycle = read(ID, &[(KEY, 2, KEY)]).unwrap().unwrap();
        assert_eq!(cycle.items.len(), 1);
        assert_eq!(cycle.attribute(KEY), None);
        assert!(read(ID + 1, &[]).unwrap().is_none());
        assert!(read(0x0101_0000, &[]).is_err());
        assert!(read(0, &[(0, 1, ID)]).is_err());
        assert!(read(0, &[(KEY, 7, ID)]).is_err());
        assert!(read(0, &[(KEY, 1, ID), (KEY, 1, ID)]).is_err());
    }

    #[test]
    fn cross_package_references_retain_the_final_string_pool_and_cookie() {
        use crate::resources::StaticAssets;
        let system = single_asset(1, "android", None);
        let app = single_asset(127, "sample", Some(0x0101_0000));
        let tables = [&system, &app];
        let assets = StaticAssets::new(&tables).unwrap();
        let resolved = assets.resolve(0x7f01_0000, 420, 36).unwrap().unwrap();
        assert_eq!(resolved.cookie, 1);
        assert_eq!(resolved.value.id, 0x0101_0000);
        assert_eq!(resolved.value.spec_flags, 0x300);
        assert_eq!(
            resolved.table.plain_string(resolved.value.data).unwrap(),
            "android"
        );
        assert!(app.resolve(0x7f01_0000, 420, 36).is_err());
        assert!(assets.resolve(0x0101_0001, 420, 36).unwrap().is_none());
        let local = single_asset(127, "sample", None);
        let tables = [&system, &local];
        let assets = StaticAssets::new(&tables).unwrap();
        let direct = assets.resolve(0x7f01_0000, 420, 36).unwrap().unwrap();
        assert_eq!(direct.cookie, 2);
        assert_eq!(
            direct.table.plain_string(direct.value.data).unwrap(),
            "sample"
        );
        assert!(StaticAssets::new(&[]).is_err());
        for bad in [
            single_asset(0, "bad", None),
            single_asset(1, "sample", None),
            single_asset(2, "android", None),
        ] {
            assert!(StaticAssets::new(&[&system, &bad]).is_err());
        }
    }

    #[test]
    fn dense_offsets_and_nested_values_are_confined_to_their_chunks() {
        let good = fixture();
        assert_eq!(Index::read(&good, 1, 2, 1).unwrap().count, 1);
        for i in 0..good.len() {
            assert!(Index::read(&good[..i], 1, 2, 1).is_err());
        }
        for (at, n) in [
            (8, 0),
            (12, u32::MAX),
            (8, 257),
            (8, 0x20001),
            (28, 769),
            (28, 65537),
            (32, 2),
            (36, 84),
            (40, 60),
            (104, 4),
            (104, u32::MAX),
            (108, 0x0008_0008),
            (112, 2),
            (116, 0x0300_0108),
            (120, 1),
        ] {
            let mut bad = good.clone();
            set(&mut bad, at, n);
            assert!(Index::read(&bad, 1, 2, 1).is_err(), "{at} {n}");
        }
        let mut bag = good;
        set(&mut bag, 108, 0x0001_0010);
        set(&mut bag, 120, u32::MAX);
        assert!(Index::read(&bag, 1, 2, 1).is_err());
        set(&mut bag, 120, 0);
        assert!(Index::read(&bag, 1, 2, 1).is_ok());
    }

    #[test]
    fn compact_block_decodes_the_key_from_the_entry_header() {
        let mut b = fixture();
        b.truncate(116);
        set(&mut b, 24, 96);
        set(&mut b, 108, 0x0308_0001);
        let index = Index::read(&b, 1, 2, 1).unwrap();
        let slot = &index.tables[&1][0];
        assert_eq!(slot.key, Some(1));
        assert_eq!(
            slot.default,
            Some(DefaultValue::Simple { kind: 3, data: 0 })
        );
        assert!(Index::read(&b, 1, 1, 1).is_err());
        set(&mut b, 112, 1);
        assert!(Index::read(&b, 1, 2, 1).is_err());
    }

    #[test]
    fn sparse_and_short_indices_use_four_byte_units_and_respect_type_counts() {
        for flag in [1, 2] {
            let mut b = fixture();
            set(&mut b, 8, 0x10001);
            set(&mut b, 28, 1 | flag << 8);
            assert_eq!(Index::read(&b, 1, 2, 1).unwrap().count, 1);
            for invalid in [1, 0x10000, 0xffff] {
                set(&mut b, 104, invalid);
                assert!(Index::read(&b, 1, 2, 1).is_err());
            }
        }
        let mut b = fixture();
        b.splice(20..20, [0; 4]);
        b.extend_from_within(112..128);
        for (at, n) in [
            (4, 24),
            (12, 2),
            (28, 120),
            (32, 513),
            (36, 2),
            (108, 4 << 16),
        ] {
            set(&mut b, at, n);
        }
        assert_eq!(Index::read(&b, 1, 2, 1).unwrap().count, 2);
        b.splice(112..112, [0; 4]);
        for (at, n) in [
            (28, 124),
            (32, 257),
            (40, 92),
            (108, 0),
            (112, (4 << 16) | 1),
        ] {
            set(&mut b, at, n);
        }
        assert_eq!(Index::read(&b, 1, 2, 1).unwrap().count, 2);
        set(&mut b, 112, 4 << 16);
        assert!(Index::read(&b, 1, 2, 1).is_err());
    }

    #[test]
    fn holes_preserve_resource_ids_across_dense_short_and_sparse_tables() {
        // Two spec slots. Only the second has a value in the type block.
        for flags in [0, 2, 1] {
            let mut data = fixture();
            data.splice(20..20, [0; 4]);
            set(&mut data, 4, 24);
            set(&mut data, 12, 2);
            set(&mut data, 32, 1 | flags << 8);
            match flags {
                0 => {
                    data.splice(108..108, u32::MAX.to_le_bytes());
                    set(&mut data, 28, 108);
                    set(&mut data, 36, 2);
                    set(&mut data, 40, 92);
                }
                2 => {
                    set(&mut data, 36, 2);
                    set(&mut data, 108, 0xffff);
                }
                _ => set(&mut data, 108, 1),
            }
            let mut table = single_asset(0x7f, "app", None);
            table.index = Index::read(&data, 1, 1, 1).unwrap();
            assert_eq!(table.entry_count(), 1);
            assert!(table.entry(0x7f01_0000).is_none());
            assert!(table
                .select_density(0x7f01_0000, 160, 36)
                .unwrap()
                .is_none());
            assert_eq!(table.entry(0x7f01_0001).unwrap().key, "title");
            assert!(table
                .select_density(0x7f01_0001, 160, 36)
                .unwrap()
                .is_some());

            // A spec with no type block is still unsupported in an APK.
            data.extend(
                [0x0010_0202_u32, 20, 2, 1, 0]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            );
            assert!(Index::read(&data, 2, 1, 1).is_err());
        }
    }

    #[test]
    fn rejects_two_entries_pointing_to_the_same_payload() {
        let mut b = fixture();
        b.splice(20..20, [0; 4]);
        b.splice(112..112, [0; 4]);
        b.extend_from_within(116..132);
        for (at, n) in [(4, 24), (12, 2), (28, 124), (36, 2), (40, 92), (112, 16)] {
            set(&mut b, at, n);
        }
        assert_eq!(Index::read(&b, 1, 2, 1).unwrap().count, 2);
        set(&mut b, 112, 0);
        assert!(Index::read(&b, 1, 2, 1).is_err());
    }
    #[test]
    fn each_configuration_must_be_unique_and_retain_the_resource_key() {
        let mut b = fixture();
        b.extend_from_within(20..);
        assert!(Index::read(&b, 1, 2, 1).is_err());
        set(&mut b, 124 + 24, 1);
        let index = Index::read(&b, 1, 2, 1).unwrap();
        assert_eq!(index.counts(), (1, 2));
        set(&mut b, 124 + 92, 1);
        assert!(Index::read(&b, 1, 2, 1).is_err());
    }
}
