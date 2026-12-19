//! Android 16 ResourceTypes.h:906–964,1448–1548. Bounded directory
//! inspection for one regular package. No overlays, split APKs or style spans.
mod framework;
pub use crate::axml::resource_xml::{XmlAttribute, XmlDocument, XmlElement};
pub use framework::{framework, FrameworkTable};
mod index;
mod resolve;
mod style;
use crate::{axml, metadata_read, ApkError};
pub use index::{DefaultValue, Entry, ResourceLocale, Selection};
pub use resolve::{AssetConfig, AssetValue, ResourceValue, StaticAssets};
use std::io::{Read, Seek};
pub use style::{Style, StyleItem};
use zip::ZipArchive;

fn invalid(reason: &str) -> ApkError {
    ApkError::InvalidMeta(format!("resources.arsc {reason}"))
}
fn word(b: &[u8], at: usize) -> Result<u32, ApkError> {
    let raw = b
        .get(at..)
        .and_then(|s| s.first_chunk::<4>())
        .ok_or_else(|| invalid("字段截断"))?;
    Ok(u32::from_le_bytes(*raw))
}

struct Chunk<'a> {
    kind: u16,
    header: usize,
    data: &'a [u8],
}
fn take<'a>(cursor: &mut &'a [u8]) -> Result<Chunk<'a>, ApkError> {
    let first = word(cursor, 0)?;
    let kind = first as u16;
    let header = (first >> 16) as usize;
    let size = word(cursor, 4)? as usize;
    if header < 8 || header > size || size > cursor.len() || (size | header) & 3 != 0 {
        return Err(invalid("块边界无效"));
    }
    let (data, rest) = cursor.split_at(size);
    *cursor = rest;
    Ok(Chunk { kind, header, data })
}

impl Chunk<'_> {
    fn pool(&self, budget: &mut usize) -> Result<Vec<String>, ApkError> {
        if self.kind != 1 || self.header != 28 {
            return Err(invalid("缺少字符串池"));
        }
        axml::pool_strings(self.data, self.header, budget, true)
            .map_err(|error| invalid(&error.to_string()))
    }
}

/// A logical package indexed by type and entry ID. Type IDs are one-based
/// and may contain gaps. Qualified lookups support density and SDK only.
#[derive(Debug)]
pub struct Directory {
    pub package: String,
    pub id: u8,
    pub strings: Vec<String>,
    styled: Vec<bool>,
    pub types: Vec<String>,
    pub keys: Vec<String>,
    pub type_specs: usize,
    pub type_blocks: usize,
    index: index::Index,
}

impl Directory {
    /// A Java String cannot represent the spans of a styled `CharSequence`.
    pub fn plain_string(&self, index: u32) -> Result<&str, ApkError> {
        let i = index as usize;
        if self.styled.get(i) == Some(&true) {
            return Err(invalid("文本包含未实现的样式"));
        }
        self.strings
            .get(i)
            .map(String::as_str)
            .ok_or_else(|| invalid("字符串索引越界"))
    }
}

// Validate bounds before any caller can expose styled text as plain text.
// Span ranges are inclusive UTF-16 code unit indices. Bound work even when
// many indices share the same long run of spans.
fn style_flags(c: &Chunk<'_>, strings: &[String]) -> Result<Vec<bool>, ApkError> {
    let count = word(c.data, 12)? as usize;
    let start = word(c.data, 24)? as usize;
    if count > strings.len() || start > c.data.len() || start % 4 != 0 {
        return Err(invalid("样式表越界"));
    }
    let data = &c.data[start..];
    let mut budget = data.len() / 4 + count;
    let mut flags = Vec::with_capacity(count);
    for (i, text) in strings.iter().take(count).enumerate() {
        let offset = word(c.data, c.header + 4 * (strings.len() + i))?;
        flags.push(offset != u32::MAX);
        if offset == u32::MAX {
            continue;
        }
        let mut at = offset as usize;
        if at % 4 != 0 {
            return Err(invalid("样式偏移未对齐"));
        }
        let len = text.encode_utf16().count();
        loop {
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| invalid("样式表读取超限"))?;
            let name = word(data, at)?;
            if name == u32::MAX {
                break;
            }
            let first = word(data, at + 4)?;
            let last = word(data, at + 8)?;
            // Android 16 tools/aapt2/ResourceUtils.cpp:967–989 and
            // libs/androidfw/StringPool.cpp:468–480. EndSpan writes the
            // UTF-16 length minus one, even for an empty span at offset 0.
            let end = last.wrapping_add(1);
            if name as usize >= strings.len() || first > end || end as usize > len {
                return Err(invalid("样式名称或范围越界"));
            }
            at += 12;
        }
    }
    Ok(flags)
}

/// Direct references to application or Android resources. Zero denotes no resource reference.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ApplicationResources {
    pub theme: u32,
    pub label: u32,
    pub icon: u32,
    pub round_icon: u32,
    pub full_backup: u32,
    pub network_security: u32,
    pub data_extraction: u32,
}

/// Manifest resource IDs and the literal alternatives needed by `ApplicationInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationMetadata {
    pub resources: ApplicationResources,
    pub non_localized_label: Option<String>,
    /// Effective Android `fullBackupContent`. False maps to -1, true to zero.
    pub full_backup_content: i32,
}

/// Require the loader package, manifest, resource table and each declared
/// resource ID to agree. This does not select a configuration or load assets.
pub fn application<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    package: &str,
) -> Result<(ApplicationResources, Directory), ApkError> {
    let (refs, table) = application_metadata(zip, package)?;
    Ok((refs, table.ok_or_else(|| invalid("需要单包资源表"))?))
}

/// Read manifest references even for aapt2's zero-package table. An absent
/// directory means no resource IDs can be resolved against this APK.
pub fn application_metadata<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    package: &str,
) -> Result<(ApplicationResources, Option<Directory>), ApkError> {
    let (metadata, table) = application_details(zip, package)?;
    Ok((metadata.resources, table))
}

/// Read and validate both literal values and resource references.
pub fn application_details<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    package: &str,
) -> Result<(ApplicationMetadata, Option<Directory>), ApkError> {
    application_details_with_framework(zip, package, None)
}

/// Read manifest references with the loader's explicit framework snapshot.
/// Neither resource directory substitutes for the other.
pub fn application_details_with_framework<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    package: &str,
    framework: Option<&FrameworkTable>,
) -> Result<(ApplicationMetadata, Option<Directory>), ApkError> {
    let xml = metadata_read::read(zip, "AndroidManifest.xml", crate::MAX_MANIFEST)?;
    let metadata = axml::resources::parse(&xml)?;
    if package.is_empty() || axml::parse_application(&xml)?.0.package != package {
        return Err(invalid("清单和加载器包名不一致"));
    }
    let bytes = metadata_read::read(zip, "resources.arsc", 64 * 1024 * 1024)?;
    let table = parse_table(&bytes)?;
    if let Some(local) = &table {
        if package != local.package {
            return Err(invalid("清单、资源包和加载器包名不一致"));
        }
    } else {
        axml::resources::require_no_local_references(&xml, package)?;
    }
    metadata.resources.validate(table.as_ref(), framework)?;
    Ok((metadata, table))
}

impl ApplicationResources {
    /// Check existence and resource type without selecting a configuration.
    /// Recheck cached metadata against the calling loader's framework.
    pub fn validate(
        self,
        local: Option<&Directory>,
        framework: Option<&FrameworkTable>,
    ) -> Result<(), ApkError> {
        if local.is_some_and(|d| d.id == 1 || d.package == "android") {
            return Err(invalid("应用资源包与框架资源包身份冲突"));
        }
        for (id, kinds) in [
            (self.theme, "style"),
            (self.label, "string"),
            (self.icon, "drawable mipmap"),
            (self.round_icon, "drawable mipmap"),
            (self.full_backup, "xml"),
            (self.network_security, "xml"),
            (self.data_extraction, "xml"),
        ] {
            if id == 0 {
                continue;
            }
            // Android 16 ResourceTypes.h:270–276, AssetManager2.cpp:735–751.
            // Only direct static references are accepted.
            let owner = if id >> 24 == 1 {
                &framework
                    .ok_or_else(|| invalid("清单引用需要 Android 框架资源表"))?
                    .directory
            } else {
                local.ok_or_else(|| invalid("清单引用需要应用资源表"))?
            };
            if !owner.entry(id).is_some_and(|entry| {
                kinds
                    .split_ascii_whitespace()
                    .any(|ty| ty == entry.type_name)
            }) {
                return Err(invalid(&format!(
                    "清单引用的资源缺失或类型不符：{id:#010x}（{kinds}）"
                )));
            }
        }
        Ok(())
    }
}

/// Read from the same bounded ZIP snapshot as the application manifest.
pub fn directory<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<Directory, ApkError> {
    let bytes = metadata_read::read(zip, "resources.arsc", 64 * 1024 * 1024)?;
    parse(&bytes)
}

fn parse(data: &[u8]) -> Result<Directory, ApkError> {
    parse_table(data)?.ok_or_else(|| invalid("需要单包资源表"))
}

fn parse_table(mut data: &[u8]) -> Result<Option<Directory>, ApkError> {
    let root = take(&mut data)?;
    if !data.is_empty() || root.kind != 2 || root.header != 12 || word(root.data, 8)? > 1 {
        return Err(invalid("需要单包资源表"));
    }
    let mut budget = 64 * 1024 * 1024;
    let mut chunks = &root.data[root.header..];
    let global = take(&mut chunks)?;
    // Android 16 ResourceTypes.h:472–501,906–912 (pool and package count).
    // AAPT2 36 emits only the empty global pool when there are no resources.
    if word(root.data, 8)? == 0 {
        if !chunks.is_empty()
            || global.data.len() != 28
            || word(global.data, 16)? & !0x101 != 0
            || !global.pool(&mut budget)?.is_empty()
        {
            return Err(invalid("零包资源表必须仅含空字符串池"));
        }
        return Ok(None);
    }
    let strings = global.pool(&mut budget)?;
    let styled = style_flags(&global, &strings)?;
    let pkg = take(&mut chunks)?;
    if !chunks.is_empty() || pkg.kind != 0x200 || pkg.header != 288 || word(pkg.data, 284)? != 0 {
        return Err(invalid("不支持的资源包头"));
    }
    let id = u8::try_from(word(pkg.data, 8)?).map_err(|_| invalid("包 ID 越界"))?;
    let name: Vec<_> = pkg.data[12..268]
        .chunks_exact(2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .collect();
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    if id == 0 || end == 0 || name[end..].iter().any(|&c| c != 0) {
        return Err(invalid("缺少或歧义的包身份"));
    }
    let package = String::from_utf16(&name[..end]).map_err(|_| invalid("无效包名"))?;
    let mut children = &pkg.data[pkg.header..];
    let mut pool = |field| {
        if word(pkg.data, field)? as usize != pkg.data.len() - children.len() {
            return Err(invalid("包内字符串池偏移不符"));
        }
        take(&mut children)?.pool(&mut budget)
    };
    let types = pool(268)?;
    let keys = pool(276)?;
    let index = index::Index::read(children, types.len(), keys.len(), strings.len())?;
    let (type_specs, type_blocks) = index.counts();
    Ok(Some(Directory {
        package,
        id,
        strings,
        styled,
        types,
        keys,
        type_specs,
        type_blocks,
        index,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_style_spans_must_still_fit_the_utf16_text() {
        let parse_span = |name, first, last| {
            // UTF-8 string pool containing "a😀" (three UTF-16 units) and "b".
            let mut bytes: Vec<u8> = [0x001c_0001_u32, 76, 2, 1, 0x100, 40, 52, 0, 8, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect();
            bytes.extend_from_slice("\x03\x05a😀\0\x01\x01b\0".as_bytes());
            bytes.extend(
                [name, first, last, u32::MAX, u32::MAX, u32::MAX]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            );
            let chunk = take(&mut bytes.as_slice())?;
            let strings = chunk.pool(&mut 1024)?;
            style_flags(&chunk, &strings)
        };
        for (first, last) in [(0, u32::MAX), (1, 0), (3, 2), (0, 2)] {
            assert_eq!(parse_span(1, first, last).unwrap(), [true]);
        }
        for (first, last) in [(1, u32::MAX), (3, 1), (4, 3), (0, 3)] {
            assert!(parse_span(1, first, last).is_err());
        }
        assert!(parse_span(2, 1, 0).is_err());
    }

    #[test]
    fn no_package_is_metadata_only_and_requires_exactly_one_empty_pool() {
        // Build Tools 36.0.0, aapt2 link with just AndroidManifest.xml.
        let empty: Vec<u8> = [0x000c_0002_u32, 40, 0, 0x001c_0001, 28, 0, 0, 0x100, 28, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert!(parse_table(&empty).unwrap().is_none());
        assert!(parse(&empty).is_err());
        for pos in 0..empty.len() {
            assert!(parse_table(&empty[..pos]).is_err());
        }
        for (offset, bad) in [
            (8, 1),
            (12, 2),
            (20, 1),
            (24, 1),
            (28, 2),
            (32, 24),
            (36, 4),
        ] {
            let mut bytes = empty.clone();
            bytes[offset] = bad;
            assert!(parse_table(&bytes).is_err(), "offset {offset}");
        }
        let mut extra = empty.clone();
        extra.extend_from_slice(&empty[12..]);
        assert!(parse_table(&extra).is_err());
        extra[4] = extra.len() as u8;
        assert!(parse_table(&extra).is_err());
    }
}
