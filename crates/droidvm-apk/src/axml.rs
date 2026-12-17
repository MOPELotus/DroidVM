//! Android 二进制 XML 的最小只读解析器。
use crate::{ApkError, ApkMeta, ApplicationEntry};
mod component;
#[cfg(test)]
mod component_fixture;
pub(crate) mod providers;
pub(crate) mod resource_xml;
pub(crate) mod resources;
pub(crate) mod services;
mod version;
pub(crate) use version::parse as application_version;

#[cfg(test)]
mod application_entry_tests;
#[cfg(test)]
mod extraction_tests;
#[cfg(test)]
mod pool_tests;

fn invalid(message: &str) -> ApkError {
    ApkError::Axml(message.into())
}
fn bytes(data: &[u8], offset: usize, length: usize) -> Result<&[u8], ApkError> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| invalid("偏移溢出"))?;
    data.get(offset..end).ok_or_else(|| invalid("数据被截断"))
}
fn u16_at(data: &[u8], offset: usize) -> Result<u16, ApkError> {
    let b = bytes(data, offset, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(data: &[u8], offset: usize) -> Result<u32, ApkError> {
    let b = bytes(data, offset, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn string(pool: &[String], index: u32) -> Result<&str, ApkError> {
    pool.get(index as usize)
        .map(String::as_str)
        .ok_or_else(|| invalid("字符串索引越界"))
}
fn length8(data: &[u8], cursor: &mut usize) -> Result<usize, ApkError> {
    let first = bytes(data, *cursor, 1)?[0];
    *cursor += 1;
    if first & 0x80 == 0 {
        return Ok(usize::from(first));
    }
    let second = bytes(data, *cursor, 1)?[0];
    *cursor += 1;
    Ok((usize::from(first & 0x7f) << 8) | usize::from(second))
}
fn length16(data: &[u8], cursor: &mut usize) -> Result<usize, ApkError> {
    let first = u16_at(data, *cursor)?;
    *cursor += 2;
    if first & 0x8000 == 0 {
        return Ok(usize::from(first));
    }
    let second = u16_at(data, *cursor)?;
    *cursor += 2;
    Ok((usize::from(first & 0x7fff) << 16) | usize::from(second))
}
fn strings(chunk: &[u8], header: usize, budget: &mut usize) -> Result<Vec<String>, ApkError> {
    pool_strings(chunk, header, budget, false)
}

// Some compiled resource pools encode supplementary code points as paired
// three-byte UTF-16 surrogates. Do not relax manifest decoding.
pub(crate) fn pool_strings(
    chunk: &[u8],
    header: usize,
    budget: &mut usize,
    resources: bool,
) -> Result<Vec<String>, ApkError> {
    if header < 28 {
        return Err(invalid("字符串池头过短"));
    }
    let count = u32_at(chunk, 8)? as usize;
    let styles = u32_at(chunk, 12)? as usize;
    let utf8 = u32_at(chunk, 16)? & 0x100 != 0;
    let start = u32_at(chunk, 20)? as usize;
    let styles_start = u32_at(chunk, 24)? as usize;
    let table_end = count
        .checked_add(styles)
        .and_then(|n| n.checked_mul(4))
        .and_then(|bytes| header.checked_add(bytes))
        .ok_or_else(|| invalid("字符串索引表长度溢出"))?;
    if start < table_end || (styles == 0) != (styles_start == 0) {
        return Err(invalid("字符串池分区无效"));
    }
    let end = if styles == 0 {
        chunk.len()
    } else {
        styles_start
    };
    let data = chunk
        .get(start..end)
        .ok_or_else(|| invalid("字符串区越界"))?;
    // Repeated and overlapping offsets can expand a small input many times.
    // Charge each decoded string, including the index storage, before copying.
    let mut charge = |size| {
        *budget = budget
            .checked_sub(size)
            .ok_or_else(|| invalid("字符串池解码超过读取上限"))?;
        Ok::<_, ApkError>(())
    };
    charge(
        count
            .checked_mul(std::mem::size_of::<String>())
            .ok_or_else(|| invalid("字符串数量溢出"))?,
    )?;
    let mut pool = Vec::with_capacity(count);
    for i in 0..count {
        let mut cursor = u32_at(chunk, header + i * 4)? as usize;
        let value = if utf8 {
            let units = length8(data, &mut cursor)?;
            let len = length8(data, &mut cursor)?;
            charge(len)?;
            let raw = bytes(data, cursor, len)?;
            let value = match std::str::from_utf8(raw) {
                Ok(s) => s.to_owned(),
                Err(_) if resources => {
                    let decoded = crate::mutf8::decode_with_limit(raw, units)?;
                    String::from_utf16(&decoded).map_err(|_| invalid("资源字符串含孤立代理项"))?
                }
                Err(_) => return Err(invalid("无效 UTF-8")),
            };
            if bytes(data, cursor + len, 1)? != [0] {
                return Err(invalid("字符串缺少终止符"));
            }
            if value.encode_utf16().count() != units {
                return Err(invalid("UTF-8 字符串码元数量不符"));
            }
            value
        } else {
            let len = length16(data, &mut cursor)?;
            charge(
                len.checked_mul(3)
                    .ok_or_else(|| invalid("UTF-16 长度溢出"))?,
            )?;
            let raw = bytes(
                data,
                cursor,
                len.checked_mul(2)
                    .ok_or_else(|| invalid("字符串长度溢出"))?,
            )?;
            if u16_at(data, cursor + raw.len())? != 0 {
                return Err(invalid("字符串缺少终止符"));
            }
            let units: Vec<_> = raw
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).map_err(|_| invalid("无效 UTF-16"))?
        };
        pool.push(value);
    }
    Ok(pool)
}
fn text_value<'a>(attr: &[u8], pool: &'a [String]) -> Result<&'a str, ApkError> {
    let raw = u32_at(attr, 8)?;
    if raw != u32::MAX {
        return string(pool, raw);
    }
    if attr[15] != 3 {
        return Err(invalid("属性不是字符串"));
    }
    string(pool, u32_at(attr, 16)?)
}
fn integer_value(attr: &[u8], pool: &[String]) -> Result<u32, ApkError> {
    if matches!(attr[15], 0x10 | 0x11) {
        return u32_at(attr, 16);
    }
    text_value(attr, pool)?
        .parse()
        .map_err(|_| invalid("属性不是整数"))
}

pub(crate) fn parse(data: &[u8]) -> Result<ApkMeta, ApkError> {
    parse_application(data).map(|(meta, _)| meta)
}

#[derive(Default)]
struct Loader {
    apps: usize,
    debuggable: Option<bool>,
    unsupported: bool,
}

impl Loader {
    fn read(
        &mut self,
        name: &str,
        id: Option<u32>,
        attr: &[u8],
        pool: &[String],
    ) -> Result<(), ApkError> {
        if name == "classLoader" || id == Some(0x0101_056b) {
            self.unsupported = true;
        }
        if id == Some(0x0101_000f) || name == "debuggable" {
            let ns = u32_at(attr, 0)?;
            if self.debuggable.is_some()
                || id != Some(0x0101_000f)
                || name != "debuggable"
                || ns == u32::MAX
                || string(pool, ns)? != "http://schemas.android.com/apk/res/android"
                || attr[15] != 0x12
            {
                self.unsupported = true;
            } else {
                self.debuggable = Some(u32_at(attr, 16)? != 0);
            }
        }
        Ok(())
    }

    fn supported(&self) -> bool {
        // Android 16 ParsingPackageUtils.java:2406 sets debuggable to false
        // when absent. A malformed or duplicate attribute still blocks the loader.
        self.apps == 1 && !self.debuggable.unwrap_or(false) && !self.unsupported
    }
}

// Only a non-debuggable application without a custom class loader
// supports this profile's fast lookup exception. Ambiguity disables that path.
pub(crate) fn parse_application(data: &[u8]) -> Result<(ApkMeta, bool), ApkError> {
    let (mut package, mut version_name, mut version_code, mut target_sdk) =
        (None, None, None, None);
    let mut loader = Loader::default();
    walk(data, false, |depth, element, attrs| {
        let application = depth == 1 && element == "application";
        if application {
            loader.apps += 1;
        }
        let pool = attrs.pool;
        attrs.each(|name, id, attr| {
            if application {
                loader.read(name, id, attr, pool)?;
            }
            match (depth, element, id) {
                (0, "manifest", _) if name == "package" && u32_at(attr, 0)? == u32::MAX => {
                    package = Some(text_value(attr, pool)?.into());
                }
                (0, "manifest", Some(0x0101_021b)) => {
                    version_code = Some(integer_value(attr, pool)?);
                }
                (0, "manifest", Some(0x0101_021c)) => {
                    version_name = Some(text_value(attr, pool)?.into());
                }
                (1, "uses-sdk", Some(0x0101_0270)) => {
                    target_sdk = Some(integer_value(attr, pool)?);
                }
                _ => {}
            }
            Ok(())
        })
    })?;
    let meta = ApkMeta {
        apk_sha256: String::new(),
        package: package.ok_or_else(|| invalid("缺少 package"))?,
        version_name: version_name.ok_or_else(|| invalid("缺少 android:versionName"))?,
        version_code: version_code.ok_or_else(|| invalid("缺少 android:versionCode"))?,
        target_sdk_version: target_sdk.ok_or_else(|| invalid("缺少 uses-sdk/targetSdkVersion"))?,
    };
    Ok((meta, loader.supported()))
}

fn application_attributes(
    data: &[u8],
    mut visit: impl FnMut(&str, Option<u32>, &[u8], &[String]) -> Result<(), ApkError>,
) -> Result<(), ApkError> {
    let mut seen = false;
    walk(data, true, |depth, element, attrs| {
        let application = depth == 1 && element == "application";
        if application {
            if seen {
                return Err(invalid("重复的 application 元素"));
            }
            seen = true;
        }
        attrs.each(|name, id, attr| {
            if application {
                visit(name, id, attr, attrs.pool)?;
            }
            Ok(())
        })
    })?;
    if !seen {
        return Err(invalid("缺少 application 元素"));
    }
    Ok(())
}

pub(crate) fn application_entry(data: &[u8]) -> Result<ApplicationEntry, ApkError> {
    let mut entry = ApplicationEntry::default();
    application_attributes(data, |name, id, attr, pool| {
        // Android 16 frameworks/base/core/res/res/values/public-final.xml.
        for (key, resource, slot) in [
            ("name", 0x0101_0003, &mut entry.name),
            ("process", 0x0101_0011, &mut entry.process),
            (
                "appComponentFactory",
                0x0101_057a,
                &mut entry.app_component_factory,
            ),
        ] {
            if name != key && id != Some(resource) {
                continue;
            }
            if slot.is_some()
                || name != key
                || id != Some(resource)
                || string(pool, u32_at(attr, 0)?)? != "http://schemas.android.com/apk/res/android"
                || u16_at(attr, 12)? != 8
                || attr[14] != 0
                || attr[15] != 3
            {
                return Err(invalid("重复或无效的应用入口属性"));
            }
            // A raw spelling cannot override a conflicting compiled string.
            let value = string(pool, u32_at(attr, 16)?)?;
            if value.contains('\0') || text_value(attr, pool)? != value {
                return Err(invalid("应用入口属性字符串无效或不一致"));
            }
            *slot = Some(value.to_owned());
            break;
        }
        Ok(())
    })?;
    Ok(entry)
}

pub(crate) fn extract_native_libs(data: &[u8]) -> Result<Option<bool>, ApkError> {
    application_boolean(data, "extractNativeLibs", 0x0101_04ea)
}

pub(crate) fn default_device_storage(data: &[u8]) -> Result<Option<bool>, ApkError> {
    application_boolean(data, "defaultToDeviceProtectedStorage", 0x0101_0504)
}

// Android 16 frameworks/base/core/res/res/values/public-final.xml.
fn application_boolean(data: &[u8], key: &str, resource: u32) -> Result<Option<bool>, ApkError> {
    let mut value = None;
    application_attributes(data, |name, id, attr, pool| {
        if name == key || id == Some(resource) {
            if value.is_some()
                || name != key
                || id != Some(resource)
                || string(pool, u32_at(attr, 0)?)? != "http://schemas.android.com/apk/res/android"
                || u16_at(attr, 12)? != 8
                || attr[14] != 0
                || attr[15] != 0x12
            {
                return Err(invalid(&format!("重复或无效的 android:{key}")));
            }
            value = Some(u32_at(attr, 16)? != 0);
        }
        Ok(())
    })?;
    Ok(value)
}

struct Attributes<'a> {
    namespace: u32,
    chunk: &'a [u8],
    start: usize,
    stride: usize,
    count: usize,
    pool: &'a [String],
    resources: &'a [u32],
}

impl<'a> Attributes<'a> {
    fn parse(
        chunk: &'a [u8],
        header: usize,
        pool: &'a [String],
        resources: &'a [u32],
    ) -> Result<Self, ApkError> {
        let start = usize::from(u16_at(chunk, header + 8)?);
        let stride = usize::from(u16_at(chunk, header + 10)?);
        let count = usize::from(u16_at(chunk, header + 12)?);
        if start < 20 || stride < 20 {
            return Err(invalid("属性布局无效"));
        }
        Ok(Self {
            namespace: u32_at(chunk, header)?,
            chunk,
            start: header + start,
            stride,
            count,
            pool,
            resources,
        })
    }

    fn each(
        &self,
        mut visit: impl FnMut(&str, Option<u32>, &[u8]) -> Result<(), ApkError>,
    ) -> Result<(), ApkError> {
        for i in 0..self.count {
            let attr = bytes(self.chunk, self.start + self.stride * i, self.stride)?;
            let value_size = usize::from(u16_at(attr, 12)?);
            if !(8..=self.stride - 12).contains(&value_size) {
                return Err(invalid("属性值长度无效"));
            }
            let name_index = u32_at(attr, 4)?;
            let name = string(self.pool, name_index)?;
            let id = self.resources.get(name_index as usize).copied();
            visit(name, id, attr)?;
        }
        Ok(())
    }
}

fn walk(
    data: &[u8],
    strict: bool,
    mut visit: impl FnMut(usize, &str, Attributes<'_>) -> Result<(), ApkError>,
) -> Result<(), ApkError> {
    if u16_at(data, 0)? != 3 || u32_at(data, 4)? as usize != data.len() {
        return Err(invalid("XML 头无效"));
    }
    let mut offset = usize::from(u16_at(data, 2)?);
    if offset < 8 {
        return Err(invalid("XML 头过短"));
    }
    let mut pool = Vec::new();
    let mut resources = Vec::new();
    let mut depth = 0_usize;
    let mut elements = Vec::new();
    let mut seen_root = false;
    let mut seen_map = false;
    let mut seen_pool = false;
    let mut string_budget = 64 * 1024 * 1024;
    while offset < data.len() {
        let kind = u16_at(data, offset)?;
        let header = usize::from(u16_at(data, offset + 2)?);
        let size = u32_at(data, offset + 4)? as usize;
        if header < 8 || size < header {
            return Err(invalid("块长度无效"));
        }
        let chunk = bytes(data, offset, size)?;
        match kind {
            1 => {
                if strict && (seen_pool || seen_map || seen_root) {
                    return Err(invalid("字符串池位置无效"));
                }
                seen_pool = true;
                pool = strings(chunk, header, &mut string_budget)?;
            }
            0x180 => {
                if strict && (seen_map || seen_root || !seen_pool) {
                    return Err(invalid("资源映射位置无效"));
                }
                seen_map = true;
                if (size - header) % 4 != 0 {
                    return Err(invalid("资源映射长度无效"));
                }
                resources = (header..size)
                    .step_by(4)
                    .map(|at| u32_at(chunk, at))
                    .collect::<Result<_, _>>()?;
            }
            0x102 => {
                if header < 16 {
                    return Err(invalid("元素头过短"));
                }
                let index = u32_at(chunk, header + 4)?;
                let element = string(&pool, index)?;
                if strict {
                    let ns = u32_at(chunk, header)?;
                    if depth == 0 {
                        if seen_root || element != "manifest" || ns != u32::MAX {
                            return Err(invalid("清单根元素无效"));
                        }
                        seen_root = true;
                    }
                    if depth == 1 && matches!(element, "application" | "uses-sdk") && ns != u32::MAX
                    {
                        return Err(invalid("清单直接子元素命名空间无效"));
                    }
                    elements.push((ns, index));
                }
                let attrs = Attributes::parse(chunk, header, &pool, &resources)?;
                if strict && attrs.start > chunk.len() {
                    return Err(invalid("属性起点越界"));
                }
                visit(depth, element, attrs)?;
                depth += 1;
            }
            0x103 => {
                if strict
                    && (header < 16
                        || elements.pop()
                            != Some((u32_at(chunk, header)?, u32_at(chunk, header + 4)?)))
                {
                    return Err(invalid("元素结束标记不匹配"));
                }
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| invalid("元素结束标记多余"))?;
            }
            _ => {}
        }
        offset += size;
    }
    if depth != 0 {
        return Err(invalid("元素未闭合"));
    }
    Ok(())
}
