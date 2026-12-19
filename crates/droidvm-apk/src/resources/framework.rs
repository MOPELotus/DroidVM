//! Public SDK resource tables may use multiple disjoint type ranges for
//! the android package, sharing one global string pool.
use super::{index::Index, invalid, style_flags, take, word, ApkError, Chunk, Directory};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct FrameworkTable {
    pub directory: Directory,
    /// Staged IDs to finalized IDs. Apply only where the caller needs remapping.
    pub aliases: BTreeMap<u32, u32>,
}

fn aliases(c: &Chunk<'_>) -> Result<BTreeMap<u32, u32>, ApkError> {
    if c.header != 12
        || c.kind != 0x206
        || (c.data.len() - 12) % 8 != 0
        || word(c.data, 8)? as usize != (c.data.len() - 12) / 8
        || c.data.len() > 12 + 8 * 65536
    {
        return Err(invalid("框架资源别名长度错误"));
    }
    let mut map = BTreeMap::new();
    for pair in c.data[12..].chunks_exact(8) {
        let source = word(pair, 0)?;
        let target = word(pair, 4)?;
        if source >> 24 != 1
            || target >> 24 != 1
            || source == target
            || map.insert(source, target).is_some()
        {
            return Err(invalid("重复或无效的框架资源别名"));
        }
    }
    Ok(map)
}

fn package(
    c: &Chunk<'_>,
    out: &mut Directory,
    budget: &mut usize,
) -> Result<Option<BTreeMap<u32, u32>>, ApkError> {
    if c.kind != 0x200
        || c.header != 288
        || word(c.data, 284)? != 0
        || word(c.data, 8)? != 1
        || !c.data[12..268].iter().copied().eq("android"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .chain(std::iter::repeat_n(0, 242)))
    {
        return Err(invalid("需要 android 框架资源包"));
    }
    let mut children = &c.data[c.header..];
    let mut pool = |pos| {
        if word(c.data, pos)? as usize != c.data.len() - children.len() {
            return Err(invalid("框架字符串池偏移错误"));
        }
        take(&mut children)?.pool(budget)
    };
    let types = pool(268)?;
    let keys = pool(276)?;
    let mut scan = children;
    let mut map = None;
    while !scan.is_empty() {
        let before = scan.len();
        let part = take(&mut scan)?;
        if part.kind == 0x206 {
            if !scan.is_empty() {
                return Err(invalid("框架别名块位置错误"));
            }
            children = &children[..children.len() - before];
            map = Some(aliases(&part)?);
        }
    }
    let index = Index::read_framework(children, types.len(), keys.len(), out.strings.len())?;
    out.merge_framework(index, &types, keys)?;
    Ok(map)
}

/// Decode an Android 16 public SDK resources.arsc snapshot, without overlays.
pub fn framework(data: &[u8]) -> Result<FrameworkTable, ApkError> {
    let mut cursor = data;
    let root = take(&mut cursor)?;
    if data.len() > 64 * 1024 * 1024 || !cursor.is_empty() || root.kind != 2 || root.header != 12 {
        return Err(invalid("框架资源表头无效"));
    }
    let count = word(data, 8)?;
    if !(1..=32).contains(&count) {
        return Err(invalid("框架资源包数量越界"));
    }
    let mut budget = 64 * 1024 * 1024;
    cursor = &data[12..];
    let global = take(&mut cursor)?;
    let strings = global.pool(&mut budget)?;
    let styled = style_flags(&global, &strings)?;
    let mut directory = Directory {
        package: "android".into(),
        id: 1,
        strings,
        styled,
        types: vec![],
        keys: vec![],
        type_specs: 0,
        type_blocks: 0,
        index: Index::default(),
    };
    let mut mappings = None;
    for _ in 0..count {
        if let Some(map) = package(&take(&mut cursor)?, &mut directory, &mut budget)? {
            if mappings.replace(map).is_some() {
                return Err(invalid("重复框架别名块"));
            }
        }
    }
    if !cursor.is_empty() {
        return Err(invalid("框架资源表尾部多余数据"));
    }
    let aliases = mappings.unwrap_or_default();
    if aliases.iter().any(|(&from, &to)| {
        directory.entry(from).is_none()
            || directory.entry(to).is_none()
            || aliases.contains_key(&to)
    }) {
        return Err(invalid("框架资源别名指向无效条目"));
    }
    Ok(FrameworkTable { directory, aliases })
}

#[test]
#[ignore = "run tests/apks/check-sdk36.sh with Android SDK Platform 36"]
fn sdk36_public_table() {
    use sha2::{Digest, Sha256};
    let fixture = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/android36-public-resources.arsc"
        )
        .into()
    });
    let bytes = std::fs::read(fixture).unwrap();
    let expected_entries = match format!("{:x}", Sha256::digest(&bytes)).as_str() {
        // Original project fixture.
        "333331ec583e9c16cc2a7c3e70d6be40b414ecace056923780fce1233e464f6b" => 14_628,
        // Google platform-36_r02.zip, android.jar, resources.arsc.
        "760f96db566cca5237fb126a2559cebe7455b07e47c15eeed050c4a73fea2d54" => 14_778,
        digest => panic!("unrecognized SDK 36 resources.arsc SHA-256 {digest}"),
    };
    assert!(super::parse(&bytes).is_err());
    let table = framework(&bytes).unwrap();
    for theme in [0x0103_0005, 0x0103_0007, 0x0103_012c, 0x0103_0224] {
        let refs = super::ApplicationResources {
            theme,
            label: 0x0104_000a,
            ..Default::default()
        };
        refs.validate(None, Some(&table)).unwrap();
    }
    let ok = table.directory.entry(0x0104_000a).unwrap();
    assert_eq!((ok.type_name, ok.key), ("string", "ok"));
    let Some(super::DefaultValue::Simple { kind: 3, data }) = ok.default else {
        panic!()
    };
    assert_eq!(table.directory.plain_string(data).unwrap(), "OK");
    assert_eq!(table.aliases[&0x01b4_0000], 0x0104_004a);
    assert_eq!(table.aliases.len(), 245);
    let tables = [&table.directory];
    let assets = super::StaticAssets::new(&tables).unwrap();
    for (tag, label) in [("zh-CN", "确定"), ("zh-TW", "確定"), ("en-GB", "OK")] {
        let locale = super::ResourceLocale::parse(tag).unwrap();
        let value = assets
            .resolve_config(0x0104_000a, 420, 36, Some(locale))
            .unwrap()
            .unwrap();
        assert_eq!(value.table.plain_string(value.value.data).unwrap(), label);
    }
    let theme = assets.style(0x0103_013f, 420, 36, None).unwrap().unwrap();
    let primary = theme.attribute(0x0101_0433).unwrap();
    assert_eq!(
        (primary.cookie, primary.style, primary.kind),
        (1, 0x0103_013f, 1)
    );
    assert_eq!(
        table.directory.entry(primary.data).unwrap().key,
        "primary_device_default_dark"
    );
    assert!(theme.items.values().any(|item| item.style == 0x0103_0005));
    let config = super::AssetConfig {
        density: 420,
        sdk: 36,
        locale: Some(super::ResourceLocale::parse("en-US").unwrap()),
        ui_mode: Some(0),
    };
    let raw = assets
        .resolve_attribute(&theme, 0x0101_0433, false, config)
        .unwrap()
        .unwrap();
    assert_eq!(
        (raw.value.id, raw.value.kind, raw.value.data),
        (0, 1, primary.data)
    );
    let resolved = assets
        .resolve_attribute(&theme, 0x0101_0433, true, config)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.cookie, 1);
    assert_eq!(resolved.value.id, 0x0106_0028);
    assert_eq!(resolved.value.kind, 0x1d);
    assert_eq!(resolved.value.spec_flags, 0x4000_1000);
    let color = table.directory.entry(resolved.value.id).unwrap();
    assert_eq!(
        color.default,
        Some(super::DefaultValue::Simple {
            kind: resolved.value.kind,
            data: resolved.value.data
        })
    );
    assert!(assets
        .resolve_attribute(&theme, 0, true, config)
        .unwrap()
        .is_none());
    assert_eq!(table.directory.entry_count(), expected_entries);
}

#[test]
fn aliases_reject_duplicate_foreign_and_truncated_records() {
    let mut raw = vec![0; 28];
    for n in [
        0x000c_0206u32,
        28,
        2,
        0x01b4_0000,
        0x0104_004a,
        0x01ff_0000,
        0x0101_064c,
    ]
    .iter()
    .enumerate()
    {
        raw[n.0 * 4..n.0 * 4 + 4].copy_from_slice(&n.1.to_le_bytes());
    }
    let check = |b: &[u8]| aliases(&take(&mut &b[..])?);
    assert_eq!(check(&raw).unwrap().len(), 2);
    for (at, n) in [
        (8, 1u32),
        (12, 0x01ff_0000),
        (16, 0x7f04_0000),
        (20, 0x0101_064c),
        (4, 24),
    ] {
        let mut bad = raw.clone();
        bad[at..at + 4].copy_from_slice(&n.to_le_bytes());
        assert!(check(&bad).is_err());
    }
}
