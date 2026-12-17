//! Android 16 ResourceTypes.h `ResXMLTree` nodes and `Res_value` attributes.
//! Read element-only binary XML, preserving compiled type and resource identity.
use super::{bytes, invalid, pool_strings, string, u16_at, u32_at, Attributes};
use crate::{
    metadata_read,
    resources::{Directory, ResourceLocale, StaticAssets},
    ApkError,
};
use std::{
    collections::HashSet,
    io::{Read, Seek},
};
use zip::ZipArchive;

/// Decoded XML with its private string pool. The parallel name indices
/// preserve the identity of repeated tags for Android's `StringBlock` cache.
#[derive(Debug, PartialEq, Eq)]
pub struct XmlDocument {
    pub strings: Vec<String>,
    pub name_indices: Vec<u32>,
    pub elements: Vec<XmlElement>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct XmlElement {
    pub depth: usize,
    pub name: String,
    pub attributes: Vec<XmlAttribute>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct XmlAttribute {
    pub namespace: Option<String>,
    pub name: String,
    pub id: Option<u32>,
    pub kind: u8,
    pub data: u32,
    /// String from the XML pool for `TYPE_STRING`, independent of resources.arsc.
    pub text: Option<String>,
}

impl Directory {
    /// Resolve one XML resource against this package and read its ZIP member.
    /// The ZIP must be the same snapshot used to obtain this directory.
    pub fn read_xml<R: Read + Seek>(
        &self,
        zip: &mut ZipArchive<R>,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<ResourceLocale>,
    ) -> Result<Vec<XmlElement>, ApkError> {
        Ok(self
            .read_xml_document(zip, id, density, sdk, locale)?
            .elements)
    }

    /// Like `read_xml`, retaining the XML pool for a pull parser.
    pub fn read_xml_document<R: Read + Seek>(
        &self,
        zip: &mut ZipArchive<R>,
        id: u32,
        density: u16,
        sdk: u16,
        locale: Option<ResourceLocale>,
    ) -> Result<XmlDocument, ApkError> {
        let table = [self];
        let resolved = StaticAssets::new(&table)?
            .resolve_config(id, density, sdk, locale)?
            .ok_or_else(|| invalid("missing XML resource"))?;
        let value = resolved.value;
        if value.kind != 3
            || self
                .entry(value.id)
                .is_none_or(|entry| entry.type_name != "xml")
        {
            return Err(invalid("expected an XML resource"));
        }
        let path = self.plain_string(value.data)?;
        if !path.starts_with("res/")
            || path.strip_suffix(".xml").is_none()
            || path.contains(['\0', '\\'])
            || path.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(invalid("invalid XML resource path"));
        }
        parse(&metadata_read::read(zip, path, crate::MAX_MANIFEST)?)
    }
}

const NONE: u32 = u32::MAX;
const BUDGET: usize = 64 * 1024 * 1024;
fn copy(s: &str, budget: &mut usize) -> Result<String, ApkError> {
    *budget = budget
        .checked_sub(s.len())
        .ok_or_else(|| invalid("expanded XML strings too large"))?;
    Ok(s.to_owned())
}

fn attributes(
    attrs: &Attributes<'_>,
    namespaces: &[(u32, u32, usize)],
    budget: &mut usize,
) -> Result<Vec<XmlAttribute>, ApkError> {
    let mut values = Vec::new();
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    attrs.each(|name, id, raw| {
        let ns = u32_at(raw, 0)?;
        let namespace = if ns == NONE {
            None
        } else {
            if !namespaces.iter().any(|&(_, uri, _)| uri == ns) {
                return Err(invalid("undeclared XML namespace"));
            }
            Some(copy(string(attrs.pool, ns)?, budget)?)
        };
        let id = id.filter(|&v| v != 0);
        if name.is_empty()
            || !names.insert((namespace.clone(), name.to_owned()))
            || id.is_some_and(|v| !ids.insert(v))
        {
            return Err(invalid("duplicate or empty XML attribute"));
        }
        if u16_at(raw, 12)? != 8 || raw[14] != 0 {
            return Err(invalid("invalid compiled XML value"));
        }
        let kind = raw[15];
        let data = u32_at(raw, 16)?;
        let source = u32_at(raw, 8)?;
        if source != NONE {
            string(attrs.pool, source)?;
        }
        let text = if kind == 3 {
            Some(copy(string(attrs.pool, data)?, budget)?)
        } else {
            None
        };
        values.push(XmlAttribute {
            namespace,
            name: copy(name, budget)?,
            id,
            kind,
            data,
            text,
        });
        Ok(())
    })?;
    Ok(values)
}

fn parse(data: &[u8]) -> Result<XmlDocument, ApkError> {
    if u32_at(data, 0)? != 0x0008_0003 || u32_at(data, 4)? as usize != data.len() {
        return Err(invalid("invalid XML resource header"));
    }
    let mut input = &data[8..];
    let mut pool = None;
    let mut resources = None;
    let mut namespaces = Vec::new();
    let mut stack = Vec::new();
    let mut elements = Vec::new();
    let mut name_indices = Vec::new();
    let mut budget = BUDGET;
    while !input.is_empty() {
        let kind = u16_at(input, 0)?;
        let header = usize::from(u16_at(input, 2)?);
        let size = u32_at(input, 4)? as usize;
        if header < 8 || size < header || (size | header) % 4 != 0 {
            return Err(invalid("invalid XML chunk length"));
        }
        let chunk = bytes(input, 0, size)?;
        input = &input[size..];
        if kind == 1 && pool.is_none() && header == 28 && u32_at(chunk, 12)? == 0 {
            pool = Some(pool_strings(chunk, header, &mut budget, true)?);
            continue;
        }
        let strings = pool
            .as_deref()
            .ok_or_else(|| invalid("missing XML string pool"))?;
        if kind == 0x180
            && header == 8
            && resources.is_none()
            && elements.is_empty()
            && namespaces.is_empty()
        {
            if (size - header) / 4 > strings.len() {
                return Err(invalid("oversized XML attribute map"));
            }
            resources = Some(
                (header..size)
                    .step_by(4)
                    .map(|i| u32_at(chunk, i))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            continue;
        }
        if header != 16 {
            return Err(invalid("unexpected XML node header"));
        }
        let ns = u32_at(chunk, header)?;
        let name = u32_at(chunk, header + 4)?;
        let text = string(strings, name)?;
        let depth = stack.len();
        match kind {
            0x100 if size == 24 && namespaces.len() < 256 => {
                if ns != NONE {
                    string(strings, ns)?;
                }
                namespaces.push((ns, name, depth));
            }
            0x101 if size == 24 && namespaces.pop() == Some((ns, name, depth)) => {}
            0x102 if ns == NONE && !text.is_empty() && (depth != 0 || elements.is_empty()) => {
                let attrs = Attributes::parse(
                    chunk,
                    header,
                    strings,
                    resources.as_deref().unwrap_or_default(),
                )?;
                if attrs.start > size || attrs.count > (size - attrs.start) / attrs.stride {
                    return Err(invalid("invalid XML attribute bounds"));
                }
                let attributes = attributes(&attrs, &namespaces, &mut budget)?;
                name_indices.push(name);
                elements.push(XmlElement {
                    depth,
                    name: copy(text, &mut budget)?,
                    attributes,
                });
                stack.push(name);
            }
            0x103 if size == 24 && ns == NONE && stack.pop() == Some(name) => {}
            _ => return Err(invalid("unsupported or mismatched XML resource node")),
        }
    }
    if elements.is_empty() || !stack.is_empty() || !namespaces.is_empty() {
        return Err(invalid("incomplete XML resource"));
    }
    Ok(XmlDocument {
        strings: pool.ok_or_else(|| invalid("missing XML string pool"))?,
        name_indices,
        elements,
    })
}

#[cfg(test)]
mod tests;
