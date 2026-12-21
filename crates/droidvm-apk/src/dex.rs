//! Bounded metadata inspection for standard little-endian DEX 035/037–040.
//! Decodes scalar static values, exception metadata and class annotations on demand.
mod annotations;
pub use annotations::{Annotation, AnnotationValue, Visibility};
mod exceptions;
mod positions;
#[cfg(test)]
mod shorty_tests;
use crate::ApkError;
pub use exceptions::{ExceptionTable, Handler, TryRange};
use serde::Serialize;

fn invalid() -> ApkError {
    ApkError::InvalidMeta("invalid or unsupported DEX metadata".into())
}

enum MemberKind {
    Field { is_static: bool },
    Method { code_offset: usize },
}

#[derive(Debug)]
pub struct Dex<'a> {
    bytes: &'a [u8],
    tables: [(usize, usize); 6],
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct MemberReference {
    pub owner: String,
    pub name: String,
    pub descriptor: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Class {
    pub name: String,
    pub parent: Option<String>,
    pub interfaces: Vec<String>,
    pub access_flags: u32,
    pub static_values_offset: u32,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    pub name: String,
    pub descriptor: String,
    pub access_flags: u32,
    pub is_static: bool,
    pub initial_value: Option<InitialValue>,
    pub initial_value_explicit: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value")]
pub enum InitialValue {
    Byte(i8),
    Short(i16),
    Char(u16),
    Int(i32),
    Long(i64),
    FloatBits(u32),
    DoubleBits(u64),
    Boolean(bool),
    Null,
    String {
        utf16: Vec<u16>,
        text: Option<String>,
    },
    Type(String),
}

impl InitialValue {
    fn default_for(descriptor: &str) -> Result<Self, ApkError> {
        Ok(match descriptor {
            "B" => Self::Byte(0),
            "S" => Self::Short(0),
            "C" => Self::Char(0),
            "I" => Self::Int(0),
            "J" => Self::Long(0),
            "F" => Self::FloatBits(0),
            "D" => Self::DoubleBits(0),
            "Z" => Self::Boolean(false),
            name if name.starts_with('[') || (name.starts_with('L') && name.ends_with(';')) => {
                Self::Null
            }
            _ => return Err(invalid()),
        })
    }
    fn matches(&self, descriptor: &str) -> bool {
        match self {
            Self::Byte(_) => descriptor == "B",
            Self::Short(_) => descriptor == "S",
            Self::Char(_) => descriptor == "C",
            Self::Int(_) => descriptor == "I",
            Self::Long(_) => descriptor == "J",
            Self::FloatBits(_) => descriptor == "F",
            Self::DoubleBits(_) => descriptor == "D",
            Self::Boolean(_) => descriptor == "Z",
            Self::String { .. } => descriptor == "Ljava/lang/String;",
            Self::Type(_) => descriptor == "Ljava/lang/Class;",
            Self::Null => descriptor.starts_with(['L', '[']),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Method {
    pub name: String,
    pub descriptor: String,
    pub access_flags: u32,
    pub code: Option<Code>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Code {
    pub registers: u16,
    pub incoming: u16,
    pub outgoing: u16,
    pub tries: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<ExceptionTable>,
    pub units: Vec<u16>,
}

impl<'a> Dex<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ApkError> {
        if bytes.len() < 112
            || bytes.len() > 128 * 1024 * 1024
            || &bytes[..4] != b"dex\n"
            || bytes[7] != 0
            || !matches!(&bytes[4..7], b"035" | b"037" | b"038" | b"039" | b"040")
        {
            return Err(invalid());
        }
        let mut dex = Self {
            bytes,
            tables: [(0, 0); 6],
        };
        if dex.u32(32)? as usize != bytes.len()
            || dex.u32(36)? != 112
            || dex.u32(40)? != 0x1234_5678
        {
            return Err(invalid());
        }
        for (index, width) in [4, 4, 12, 8, 8, 32].into_iter().enumerate() {
            let count = dex.u32(56 + index * 8)? as usize;
            let offset = dex.u32(60 + index * 8)? as usize;
            if count != 0 && (offset < 112 || offset % 4 != 0) {
                return Err(invalid());
            }
            dex.slice(offset, count.checked_mul(width).ok_or_else(invalid)?)?;
            dex.tables[index] = (count, offset);
        }
        Ok(dex)
    }

    /// Verify the DEX header's Adler-32 separately from metadata parsing.
    /// Android 16 ART `dex_file.cc` lines 72–83 start at the SHA-1 signature and
    /// include it. [`Self::parse`] already verifies that `file_size` equals the
    /// input length. This check does not recompute the signature.
    pub fn verify_checksum(&self) -> Result<(), ApkError> {
        let expected = self.u32(8)?;
        if adler2::adler32_slice(&self.bytes[12..]) != expected {
            return Err(ApkError::InvalidMeta(
                "DEX Adler-32 checksum mismatch".into(),
            ));
        }
        Ok(())
    }

    fn slice(&self, offset: usize, size: usize) -> Result<&'a [u8], ApkError> {
        self.bytes
            .get(offset..offset.checked_add(size).ok_or_else(invalid)?)
            .ok_or_else(invalid)
    }
    fn u16(&self, offset: usize) -> Result<u16, ApkError> {
        Ok(u16::from_le_bytes(
            self.slice(offset, 2)?.try_into().unwrap(),
        ))
    }
    fn u32(&self, offset: usize) -> Result<u32, ApkError> {
        Ok(u32::from_le_bytes(
            self.slice(offset, 4)?.try_into().unwrap(),
        ))
    }
    fn entry(&self, table: usize, index: usize, width: usize) -> Result<usize, ApkError> {
        let (count, offset) = self.tables[table];
        if index >= count {
            return Err(invalid());
        }
        Ok(offset + index * width)
    }
    fn uleb(&self, cursor: &mut usize) -> Result<u32, ApkError> {
        let mut value = 0;
        for shift in (0..35).step_by(7) {
            let byte = *self.slice(*cursor, 1)?.first().unwrap();
            *cursor += 1;
            if shift == 28 && byte > 15 {
                return Err(invalid());
            }
            value |= u32::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(invalid())
    }
    /// Decode a DEX string to UTF-16 code units, preserving surrogate values.
    pub fn string_units(&self, index: usize) -> Result<Vec<u16>, ApkError> {
        let mut cursor = self.u32(self.entry(0, index, 4)?)? as usize;
        let length = self.uleb(&mut cursor)? as usize;
        if length > self.bytes.len() {
            return Err(invalid());
        }
        let remaining = self.bytes.get(cursor..).ok_or_else(invalid)?;
        let size = remaining
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(invalid)?;
        let units = crate::mutf8::decode_with_limit(&remaining[..size], length)?;
        if units.len() != length {
            return Err(invalid());
        }
        Ok(units)
    }
    fn string(&self, index: usize) -> Result<String, ApkError> {
        String::from_utf16(&self.string_units(index)?).map_err(|_| invalid())
    }
    fn typ(&self, index: usize) -> Result<String, ApkError> {
        self.string(self.u32(self.entry(1, index, 4)?)? as usize)
    }
    /// Resolve a file-local type index without interpreting it as a class definition.
    pub fn type_descriptor(&self, index: usize) -> Result<String, ApkError> {
        self.typ(index)
    }
    fn type_list(&self, offset: usize) -> Result<Vec<String>, ApkError> {
        if offset == 0 {
            return Ok(Vec::new());
        }
        let count = self.u32(offset)? as usize;
        self.slice(offset + 4, count.checked_mul(2).ok_or_else(invalid)?)?;
        (0..count)
            .map(|index| self.typ(self.u16(offset + 4 + index * 2)? as usize))
            .collect()
    }
    pub fn field_reference(&self, index: usize) -> Result<MemberReference, ApkError> {
        let entry = self.entry(3, index, 8)?;
        Ok(MemberReference {
            owner: self.typ(self.u16(entry)? as usize)?,
            name: self.string(self.u32(entry + 4)? as usize)?,
            descriptor: self.typ(self.u16(entry + 2)? as usize)?,
        })
    }
    pub fn method_reference(&self, index: usize) -> Result<MemberReference, ApkError> {
        let entry = self.entry(4, index, 8)?;
        Ok(MemberReference {
            owner: self.typ(self.u16(entry)? as usize)?,
            name: self.string(self.u32(entry + 4)? as usize)?,
            descriptor: self.prototype(self.u16(entry + 2)? as usize)?,
        })
    }
    /// Find a file-local method ID, including references without a definition.
    /// Check all ID bounds and the strict (class, name, prototype) ordering.
    /// Decode each owner once per group and only inspect matching prototypes.
    pub fn method_index(&self, target: &MemberReference) -> Result<Option<u32>, ApkError> {
        let (count, offset) = self.tables[4];
        let mut previous = None;
        let mut owner_matches = false;
        let mut name_matches = false;
        let mut result = None;
        for index in 0..count {
            let entry = offset + index * 8;
            let owner = usize::from(self.u16(entry)?);
            let proto = usize::from(self.u16(entry + 2)?);
            let name = self.u32(entry + 4)? as usize;
            let key = (owner, name, proto);
            if owner >= self.tables[1].0
                || name >= self.tables[0].0
                || proto >= self.tables[2].0
                || previous.is_some_and(|last| key <= last)
            {
                return Err(invalid());
            }
            if previous.is_none_or(|(class, _, _)| owner != class) {
                owner_matches = self.typ(owner)? == target.owner;
            }
            if owner_matches {
                if previous.is_none_or(|(class, method, _)| owner != class || name != method) {
                    name_matches = self.string(name)? == target.name;
                }
                if name_matches && self.prototype(proto)? == target.descriptor {
                    if result.is_some() {
                        return Err(invalid());
                    }
                    result = Some(u32::try_from(index).map_err(|_| invalid())?);
                }
            }
            previous = Some(key);
        }
        Ok(result)
    }

    fn prototype(&self, index: usize) -> Result<String, ApkError> {
        // ART CheckShortyDescriptorMatch treats both arrays and objects as L.
        // V is reserved for the return type, which comes first in the shorty.
        fn check(code: u8, typ: &str, is_return: bool) -> Result<(), ApkError> {
            let expected = match typ.as_bytes() {
                [b'L' | b'[', ..] => b'L',
                [b'V'] if is_return => b'V',
                [c @ (b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z')] => *c,
                _ => return Err(invalid()),
            };
            if code != expected {
                return Err(invalid());
            }
            Ok(())
        }
        let entry = self.entry(2, index, 12)?;
        let shorty = self.string(self.u32(entry)? as usize)?;
        let mut codes = shorty.bytes();
        let return_type = self.typ(self.u32(entry + 4)? as usize)?;
        check(codes.next().ok_or_else(invalid)?, &return_type, true)?;
        let mut result = "(".to_owned();
        let parameters = self.u32(entry + 8)? as usize;
        let count = if parameters == 0 {
            0
        } else {
            self.u32(parameters)? as usize
        };
        if count != codes.len() {
            return Err(invalid());
        }
        if count != 0 {
            self.slice(parameters + 4, count.checked_mul(2).ok_or_else(invalid)?)?;
            for (index, code) in codes.enumerate() {
                let parameter = self.typ(self.u16(parameters + 4 + index * 2)? as usize)?;
                check(code, &parameter, false)?;
                result.push_str(&parameter);
            }
        }
        result.push(')');
        result.push_str(&return_type);
        Ok(result)
    }
    fn code_bytes(&self, offset: usize) -> Result<&'a [u8], ApkError> {
        if offset % 4 != 0 {
            return Err(invalid());
        }
        self.slice(offset, 16)?;
        let count = self.u32(offset + 12)? as usize;
        if self.u16(offset + 2)? > self.u16(offset)? {
            return Err(invalid());
        }
        self.slice(offset + 16, count.checked_mul(2).ok_or_else(invalid)?)
    }
    fn code(&self, offset: usize) -> Result<Code, ApkError> {
        let bytes = self.code_bytes(offset)?;
        let count = bytes.len() / 2;
        let tries = self.u16(offset + 6)?;
        Ok(Code {
            registers: self.u16(offset)?,
            incoming: self.u16(offset + 2)?,
            outgoing: self.u16(offset + 4)?,
            tries,
            exceptions: exceptions::parse(self, offset, count, tries)?,
            units: bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes(pair.try_into().unwrap()))
                .collect(),
        })
    }
    /// Number of entries in the DEX class definition table.
    pub fn class_count(&self) -> usize {
        self.tables[5].0
    }

    fn class_header(&self, index: usize) -> Result<(usize, usize, String), ApkError> {
        let offset = self.entry(5, index, 32)?;
        let owner = self.u32(offset)? as usize;
        Ok((offset, owner, self.typ(owner)?))
    }

    /// Resolve a class definition index without reading its members or initial values.
    pub fn class_descriptor(&self, index: usize) -> Result<String, ApkError> {
        let (_, _, name) = self.class_header(index)?;
        Ok(name)
    }

    /// Decode one class definition by table position, independently of earlier entries.
    pub fn class_at(&self, index: usize) -> Result<Class, ApkError> {
        let (offset, owner, name) = self.class_header(index)?;
        self.decode_class(offset, owner, name)
    }

    /// Search in definition order. Only the first matching class body is decoded.
    pub fn class(&self, descriptor: &str) -> Result<Option<Class>, ApkError> {
        for index in 0..self.class_count() {
            let (offset, owner, name) = self.class_header(index)?;
            if name == descriptor {
                return self.decode_class(offset, owner, name).map(Some);
            }
        }
        Ok(None)
    }

    fn decode_class(&self, offset: usize, owner: usize, name: String) -> Result<Class, ApkError> {
        let parent = self.u32(offset + 8)?;
        let mut class = Class {
            name,
            parent: if parent == u32::MAX {
                None
            } else {
                Some(self.typ(parent as usize)?)
            },
            interfaces: self.type_list(self.u32(offset + 12)? as usize)?,
            access_flags: self.u32(offset + 4)?,
            static_values_offset: self.u32(offset + 28)?,
            fields: Vec::new(),
            methods: Vec::new(),
        };
        self.members(owner, self.u32(offset + 24)? as usize, &mut class)?;
        self.static_values(&mut class)?;
        Ok(class)
    }

    fn static_values(&self, class: &mut Class) -> Result<(), ApkError> {
        let mut cursor = class.static_values_offset as usize;
        let count = if cursor == 0 {
            0
        } else {
            self.uleb(&mut cursor)? as usize
        };
        let fields: Vec<_> = class
            .fields
            .iter_mut()
            .filter(|field| field.is_static)
            .collect();
        if count > fields.len() {
            return Err(invalid());
        }
        for (index, field) in fields.into_iter().enumerate() {
            let value = if index < count {
                self.encoded_value(&mut cursor)?
            } else {
                InitialValue::default_for(&field.descriptor)?
            };
            if !value.matches(&field.descriptor) {
                return Err(invalid());
            }
            field.initial_value = Some(value);
            field.initial_value_explicit = index < count;
        }
        Ok(())
    }

    fn encoded_value(&self, cursor: &mut usize) -> Result<InitialValue, ApkError> {
        let header = self.slice(*cursor, 1)?[0];
        *cursor += 1;
        let kind = header & 31;
        let argument = header >> 5;
        if kind == 0x1e && argument == 0 {
            return Ok(InitialValue::Null);
        }
        if kind == 0x1f && argument <= 1 {
            return Ok(InitialValue::Boolean(argument != 0));
        }
        let maximum = match kind {
            0x00 => 0,
            0x02 | 0x03 => 1,
            0x04 | 0x10 | 0x17 | 0x18 => 3,
            0x06 | 0x11 => 7,
            _ => return Err(invalid()), // arrays, annotations and other reference constants need a model.
        };
        if argument > maximum {
            return Err(invalid());
        }
        let size = usize::from(argument) + 1;
        let bytes = self.slice(*cursor, size)?;
        *cursor += size;
        let raw = bytes
            .iter()
            .enumerate()
            .fold(0_u64, |value, (index, byte)| {
                value | (u64::from(*byte) << (index * 8))
            });
        let shift = (8 - size) * 8;
        let signed = ((raw << shift) as i64) >> shift;
        Ok(match kind {
            0x00 => InitialValue::Byte(signed as i8),
            0x02 => InitialValue::Short(signed as i16),
            0x03 => InitialValue::Char(raw as u16),
            0x04 => InitialValue::Int(signed as i32),
            0x06 => InitialValue::Long(signed),
            0x10 => InitialValue::FloatBits((raw as u32) << ((4 - size) * 8)),
            0x11 => InitialValue::DoubleBits(raw << shift),
            0x17 => {
                let utf16 = self.string_units(raw as usize)?;
                let text = String::from_utf16(&utf16).ok();
                InitialValue::String { utf16, text }
            }
            0x18 => InitialValue::Type(self.typ(raw as usize)?),
            _ => return Err(invalid()),
        })
    }

    fn members(&self, owner: usize, cursor: usize, class: &mut Class) -> Result<(), ApkError> {
        self.visit_members(owner, cursor, |entry, access_flags, kind| {
            let name = self.string(self.u32(entry + 4)? as usize)?;
            let type_or_proto = self.u16(entry + 2)? as usize;
            match kind {
                MemberKind::Field { is_static } => class.fields.push(Field {
                    name,
                    descriptor: self.typ(type_or_proto)?,
                    access_flags,
                    is_static,
                    initial_value: None,
                    initial_value_explicit: false,
                }),
                MemberKind::Method { code_offset } => class.methods.push(Method {
                    name,
                    descriptor: self.prototype(type_or_proto)?,
                    access_flags,
                    code: (code_offset != 0)
                        .then(|| self.code(code_offset))
                        .transpose()?,
                }),
            }
            Ok(())
        })
    }

    // Keep class_data_item deltas and flag validation shared with source lookup.
    fn visit_members(
        &self,
        owner: usize,
        mut cursor: usize,
        mut visit: impl FnMut(usize, u32, MemberKind) -> Result<(), ApkError>,
    ) -> Result<(), ApkError> {
        const ACC_NATIVE: u32 = 0x0100;
        const ACC_ABSTRACT: u32 = 0x0400;
        if cursor == 0 {
            return Ok(());
        }
        let mut counts = [0; 4];
        for count in &mut counts {
            *count = self.uleb(&mut cursor)? as usize;
        }
        if counts[..2].iter().any(|count| *count > self.tables[3].0)
            || counts[2..].iter().any(|count| *count > self.tables[4].0)
        {
            return Err(invalid());
        }
        // Both method lists are strictly increasing but can interleave. Keep
        // only validated IDs, without reserving space from untrusted counts.
        let mut direct_ids = Vec::new();
        for (group, count) in counts.into_iter().enumerate() {
            let mut index = 0_usize;
            for item in 0..count {
                let difference = self.uleb(&mut cursor)? as usize;
                if item != 0 && difference == 0 {
                    return Err(invalid());
                }
                index = index.checked_add(difference).ok_or_else(invalid)?;
                let access_flags = self.uleb(&mut cursor)?;
                let entry = self.entry(if group < 2 { 3 } else { 4 }, index, 8)?;
                if self.u16(entry)? as usize != owner {
                    return Err(invalid());
                }
                // entry() bounded this index by the on-disk u32 table count.
                if group == 2 && counts[3] != 0 {
                    direct_ids.push(index as u32);
                } else if group == 3 && direct_ids.binary_search(&(index as u32)).is_ok() {
                    return Err(invalid());
                }
                let kind = if group < 2 {
                    MemberKind::Field {
                        is_static: group == 0,
                    }
                } else {
                    let code_offset = self.uleb(&mut cursor)? as usize;
                    // ART DexFileVerifier::CheckMethodAccessFlags requires code
                    // for concrete methods and forbids it for native/abstract ones.
                    let no_code = access_flags & (ACC_NATIVE | ACC_ABSTRACT) != 0;
                    if (code_offset == 0) != no_code {
                        return Err(invalid());
                    }
                    MemberKind::Method { code_offset }
                };
                visit(entry, access_flags, kind)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header(size: usize) -> Vec<u8> {
        let mut bytes = vec![0; size];
        bytes[..8].copy_from_slice(b"dex\n039\0");
        bytes[32..36].copy_from_slice(&(size as u32).to_le_bytes());
        bytes[36..40].copy_from_slice(&112_u32.to_le_bytes());
        bytes[40..44].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn checksum_covers_the_signature_through_the_last_byte_and_is_opt_in() {
        let mut bytes = header(116);
        bytes[12] = 0x5a;
        bytes[31] = 0xa5;
        bytes[112..].copy_from_slice(b"data");
        // Independent zlib.adler32(bytes[12:]) vector. Magic and version are excluded.
        bytes[8..12].copy_from_slice(&0xf9c9_0492_u32.to_le_bytes());
        for version in [b"035", b"037", b"038", b"039", b"040"] {
            bytes[4..7].copy_from_slice(version);
            Dex::parse(&bytes).unwrap().verify_checksum().unwrap();
        }
        for offset in [8, 12, 31, 115] {
            let mut damaged = bytes.clone();
            damaged[offset] ^= 1;
            let dex = Dex::parse(&damaged).unwrap();
            assert!(matches!(
                dex.verify_checksum(),
                Err(ApkError::InvalidMeta(_))
            ));
        }
    }

    fn two_classes() -> Vec<u8> {
        let mut bytes = header(202);
        // Type table A, B. Class definitions B, A with B as A's parent.
        for (offset, value) in [
            (56, 2_u32),
            (60, 112),
            (64, 2),
            (68, 120),
            (96, 2),
            (100, 128),
            (112, 192),
            (116, 197),
            (124, 1),
            (128, 1),
            (132, 1),
            (136, u32::MAX),
            (164, 0x11),
            (168, 1),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[192..].copy_from_slice(b"\x03LA;\0\x03LB;\0");
        bytes
    }

    fn annotated(value: &[u8]) -> Vec<u8> {
        let mut bytes = two_classes();
        bytes.resize(228, 0);
        for (offset, word) in [(148, 204u32), (204, 220), (220, 1), (224, 228)] {
            bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, 0, 1, 1]);
        bytes.extend_from_slice(value);
        let size = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn class_annotations_decode_nested_values_and_filter_visibility() {
        let bytes = annotated(&[0x1d, 1, 1, 0, 0x3f]);
        let dex = Dex::parse(&bytes).unwrap();
        assert!(dex
            .class_annotations("LA;", Visibility::Runtime)
            .unwrap()
            .is_empty());
        assert!(dex
            .class_annotations("LB;", Visibility::Build)
            .unwrap()
            .is_empty());
        let found = dex.class_annotations("LB;", Visibility::Runtime).unwrap();
        assert_eq!(found[0].descriptor, "LA;");
        let AnnotationValue::Nested(inner) = &found[0].elements["LB;"] else {
            panic!()
        };
        assert_eq!(inner.descriptor, "LB;");
        assert!(matches!(
            inner.elements["LA;"],
            AnnotationValue::Boolean(true)
        ));
    }

    #[test]
    fn broken_annotation_data_does_not_report_absence() {
        for value in [
            &[][..],
            &[0x5f],
            &[0x1c, 2, 0x1f],
            &[0x1d, 2, 0],
            &[0x17, 2],
            &[0x1d, 1, 2, 0, 0x1f, 0, 0x1f],
        ] {
            let bytes = annotated(value);
            assert!(Dex::parse(&bytes)
                .unwrap()
                .class_annotations("LB;", Visibility::Runtime)
                .is_err());
        }
        let mut bytes = annotated(&[0x1c, 1].repeat(33));
        assert!(Dex::parse(&bytes)
            .unwrap()
            .class_annotations("LB;", Visibility::Runtime)
            .is_err());
        bytes[204..208].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Dex::parse(&bytes)
            .unwrap()
            .class_annotations("LB;", Visibility::Runtime)
            .is_err());
    }

    #[test]
    fn indexed_class_access_uses_definition_order_and_checks_bounds() {
        let bytes = two_classes();
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.class_count(), 2);
        assert_eq!(dex.type_descriptor(0).unwrap(), "LA;");
        assert_eq!(dex.class_descriptor(0).unwrap(), "LB;");
        assert_eq!(dex.class_descriptor(1).unwrap(), "LA;");
        let child = dex.class_at(1).unwrap();
        assert_eq!(child.name, "LA;");
        assert_eq!(child.parent.as_deref(), Some("LB;"));
        assert_eq!(child.access_flags, 0x11);
        for index in [2, usize::MAX] {
            assert!(dex.class_descriptor(index).is_err());
            assert!(dex.class_at(index).is_err());
        }
    }

    #[test]
    fn class_lookup_decodes_members_only_for_the_first_match() {
        let mut bytes = two_classes();
        bytes[152..156].copy_from_slice(&u32::MAX.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.class_descriptor(0).unwrap(), "LB;");
        assert!(dex.class_at(0).is_err());
        assert!(dex.class("LB;").is_err());
        assert_eq!(dex.class("LA;").unwrap().unwrap().access_flags, 0x11);
        assert!(dex.class("LMissing;").unwrap().is_none());

        // The first definition wins, even when another has the same descriptor.
        bytes[152..156].fill(0);
        bytes[160..164].copy_from_slice(&1_u32.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.class("LB;").unwrap().unwrap().access_flags, 1);
    }

    #[test]
    fn linear_lookup_propagates_only_descriptor_errors_before_the_match() {
        let mut bytes = two_classes();
        bytes[128..132].copy_from_slice(&u32::MAX.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert!(dex.class_descriptor(0).is_err());
        assert!(dex.class("LA;").is_err());
        assert_eq!(dex.class_at(1).unwrap().name, "LA;");

        bytes[128..132].copy_from_slice(&1_u32.to_le_bytes());
        bytes[160..164].copy_from_slice(&u32::MAX.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.class("LB;").unwrap().unwrap().name, "LB;");
        assert!(dex.class("LMissing;").is_err());
    }

    fn string_fixture(encoded: &[u8]) -> Vec<u8> {
        let mut bytes = header(116 + encoded.len());
        bytes[56..60].copy_from_slice(&1_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&112_u32.to_le_bytes());
        bytes[112..116].copy_from_slice(&116_u32.to_le_bytes());
        bytes[116..].copy_from_slice(encoded);
        bytes
    }
    fn value(bytes: &[u8]) -> Result<InitialValue, ApkError> {
        Dex {
            bytes,
            tables: [(0, 0); 6],
        }
        .encoded_value(&mut 0)
    }
    #[test]
    fn scalar_static_values_apply_signed_and_right_zero_extensions() {
        assert_eq!(value(&[0, 0x80]).unwrap(), InitialValue::Byte(-128));
        assert_eq!(value(&[2, 0xff]).unwrap(), InitialValue::Short(-1));
        assert_eq!(
            value(&[0x23, 0xff, 0xff]).unwrap(),
            InitialValue::Char(65535)
        );
        assert_eq!(value(&[4, 0x80]).unwrap(), InitialValue::Int(-128));
        assert_eq!(
            value(&[0xe6, 0, 0, 0, 0, 0, 0, 0, 0x80]).unwrap(),
            InitialValue::Long(i64::MIN)
        );
        assert_eq!(
            value(&[0x30, 0x80, 0x3f]).unwrap(),
            InitialValue::FloatBits(1_f32.to_bits())
        );
        assert_eq!(
            value(&[0x31, 0xf0, 0x3f]).unwrap(),
            InitialValue::DoubleBits(1_f64.to_bits())
        );
        assert_eq!(
            value(&[0x10, 0x80]).unwrap(),
            InitialValue::FloatBits((-0_f32).to_bits())
        );
        assert_eq!(value(&[0x1f]).unwrap(), InitialValue::Boolean(false));
        assert_eq!(value(&[0x3f]).unwrap(), InitialValue::Boolean(true));
        assert_eq!(value(&[0x1e]).unwrap(), InitialValue::Null);
        for bytes in [
            &[0x20, 1, 2][..],
            &[0x5f],
            &[0x3e],
            &[0x90, 0, 0, 0, 0, 0],
            &[4],
            &[0x1c],
        ] {
            assert!(value(bytes).is_err());
        }
    }
    fn field(descriptor: &str, is_static: bool) -> Field {
        Field {
            name: "field".into(),
            descriptor: descriptor.into(),
            access_flags: if is_static { 8 } else { 0 },
            is_static,
            initial_value: None,
            initial_value_explicit: false,
        }
    }
    fn class(fields: Vec<Field>, offset: u32) -> Class {
        Class {
            name: "LTest;".into(),
            parent: None,
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: offset,
            fields,
            methods: vec![],
        }
    }
    #[test]
    fn omitted_static_values_get_typed_defaults_but_instances_do_not() {
        let dex = Dex {
            bytes: &[0, 1, 4, 9],
            tables: [(0, 0); 6],
        };
        let mut class = class(
            vec![
                field("I", true),
                field("J", true),
                field("[C", true),
                field("Z", true),
                field("I", false),
            ],
            1,
        );
        dex.static_values(&mut class).unwrap();
        assert_eq!(class.fields[0].initial_value, Some(InitialValue::Int(9)));
        assert!(class.fields[0].initial_value_explicit);
        assert_eq!(class.fields[1].initial_value, Some(InitialValue::Long(0)));
        assert_eq!(class.fields[2].initial_value, Some(InitialValue::Null));
        assert_eq!(
            class.fields[3].initial_value,
            Some(InitialValue::Boolean(false))
        );
        assert!(!class.fields[1].initial_value_explicit);
        assert_eq!(class.fields[4].initial_value, None);
    }
    #[test]
    fn static_value_count_and_field_type_must_match() {
        let dex = Dex {
            bytes: &[0, 2],
            tables: [(0, 0); 6],
        };
        assert!(dex
            .static_values(&mut class(vec![field("I", true)], 1))
            .is_err());
        let dex = Dex {
            bytes: &[0, 1, 4, 1],
            tables: [(0, 0); 6],
        };
        assert!(dex
            .static_values(&mut class(vec![field("J", true)], 1))
            .is_err());
        assert!(dex
            .static_values(&mut class(vec![field("V", true)], 0))
            .is_err());
    }
    #[test]
    fn encoded_string_preserves_utf16_and_checks_reference_bounds() {
        let mut bytes = string_fixture(&[1, 0xed, 0xa0, 0x80, 0]);
        let offset = bytes.len();
        bytes.extend_from_slice(&[0x17, 0]);
        let size = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&size.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(
            dex.encoded_value(&mut offset.clone()).unwrap(),
            InitialValue::String {
                utf16: vec![0xd800],
                text: None
            }
        );
        assert!(value(&[0x17, 5]).is_err());
        assert!(value(&[0x18, 5]).is_err());
    }

    #[test]
    fn method_code_offset_agrees_with_native_and_abstract_flags() {
        // Local tables for one virtual LTest;.m()V. Keep a valid code_item
        // even for the negative cases so a bad body cannot mask a flag error.
        let decode = |flags: &[u8], code_offset: u8| {
            let mut data = vec![0; 56];
            let tables = [(3, 0), (2, 12), (1, 20), (0, 0), (1, 32), (0, 0)];
            data[..12].copy_from_slice(&[40, 0, 0, 0, 48, 0, 0, 0, 51, 0, 0, 0]);
            data[40..54].copy_from_slice(b"\x06LTest;\0\x01V\0\x01m\0");
            data[16] = 1; // type[1] = V
            data[20] = 1; // shorty = V
            data[24] = 1; // return_type_idx = V
            data[36] = 2; // name_idx = m

            // One incoming register for this, one return-void instruction.
            data.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0x0e, 0]);
            let start = data.len();
            data.extend_from_slice(&[0, 0, 0, 1, 0]);
            data.extend_from_slice(flags);
            data.push(code_offset);
            let dex = Dex {
                bytes: &data,
                tables,
            };
            let mut owner = class(vec![], 0);
            owner.access_flags = 0x401; // public abstract class
            dex.members(0, start, &mut owner)?;
            Ok::<_, ApkError>(owner.methods.remove(0))
        };
        let ordinary = decode(&[1], 56).unwrap();
        assert_eq!(ordinary.code.unwrap().units, [0x0e]);
        assert!(decode(&[1], 0).is_err());
        // ULEB128 for public native (0x101) and public abstract (0x401).
        for flags in [[0x81, 2], [0x81, 8]] {
            assert!(decode(&flags, 0).unwrap().code.is_none());
            assert!(decode(&flags, 56).is_err());
        }
    }

    fn method_fixture() -> (Vec<u8>, [(usize, usize); 6]) {
        // Local tables for LTest; with a()V, a(I)V, b()V and b(I)V.
        let mut bytes = vec![0; 120];
        let tables = [(6, 96), (3, 20), (2, 32), (0, 0), (4, 56), (0, 0)];
        for (i, text) in ["LTest;", "I", "V", "a", "b", "VI"].into_iter().enumerate() {
            let offset = bytes.len() as u32;
            bytes[96 + i * 4..100 + i * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        bytes[24] = 1;
        bytes[28] = 2;
        bytes[32] = 2; // shorty V
        bytes[36] = 2;
        bytes[44] = 5; // shorty VI

        bytes[48] = 2;
        bytes[52] = 88;
        bytes[88] = 1;
        bytes[92] = 1;
        for i in 0..4 {
            bytes[56 + 8 * i + 2] = (i % 2) as u8;
            bytes[56 + 8 * i + 4] = (3 + i / 2) as u8;
        }
        (bytes, tables)
    }

    #[test]
    fn method_index_preserves_overload_ids_and_checks_all_three_keys() {
        let (bytes, tables) = method_fixture();
        let dex = Dex {
            bytes: &bytes,
            tables,
        };
        for i in 0..4 {
            let target = dex.method_reference(i).unwrap();
            assert_eq!(dex.method_index(&target).unwrap(), Some(i as u32));
        }
        let target = dex.method_reference(3).unwrap();
        for (owner, name, descriptor) in [
            ("LOther;", "b", "(I)V"),
            ("LTest;", "c", "(I)V"),
            ("LTest;", "b", "(J)V"),
        ] {
            let missing = MemberReference {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert_eq!(dex.method_index(&missing).unwrap(), None);
        }
        assert_eq!(dex.method_index(&target).unwrap(), Some(3));
    }

    #[test]
    fn method_index_rejects_bad_references_and_ambiguous_ids() {
        let (bytes, tables) = method_fixture();
        let dex = Dex {
            bytes: &bytes,
            tables,
        };
        let first = dex.method_reference(0).unwrap();
        for (offset, value) in [
            (80, 3),
            (82, 2),
            (84, 6), // out-of-range owner, proto, name
            (82, 0),
            (84, 3), // duplicate or descending keys after the match
            (32, 5), // wrong shorty for ()V
            (44, 2), // wrong shorty for (I)V
        ] {
            let mut corrupt = bytes.clone();
            corrupt[offset] = value;
            let broken = Dex {
                bytes: &corrupt,
                tables,
            };
            assert!(broken.method_index(&first).is_err(), "byte {offset}");
        }
    }

    #[test]
    fn method_groups_allow_interleaved_overloads_but_cannot_share_an_index() {
        let (bytes, tables) = method_fixture();
        let decode = |direct: [u8; 2], virtuals: [u8; 2]| {
            let mut data = bytes.clone();
            let start = data.len();
            data.extend_from_slice(&[0, 0, 2, 2]);
            for delta in direct {
                data.extend_from_slice(&[delta, 0x89, 2, 0]); // public static native
            }
            for delta in virtuals {
                data.extend_from_slice(&[delta, 0x81, 2, 0]); // public native
            }
            let dex = Dex {
                bytes: &data,
                tables,
            };
            let mut owner = class(vec![], 0);
            dex.members(0, start, &mut owner).map(|()| owner.methods)
        };
        let methods = decode([0, 2], [1, 2]).unwrap();
        assert_eq!(methods[0].name, methods[2].name);
        assert_eq!(methods[0].descriptor, "()V");
        assert_eq!(methods[2].descriptor, "(I)V");
        assert_eq!(decode([1, 2], [0, 2]).unwrap().len(), 4);
        assert!(decode([0, 2], [0, 1]).is_err());
        assert!(decode([0, 2], [1, 1]).is_err());
    }

    #[test]
    fn member_references_resolve_owner_name_type_and_prototype() {
        let mut bytes = header(172);
        for (index, count, offset) in [
            (0, 5_u32, 112_u32),
            (1, 3, 132),
            (2, 1, 144),
            (3, 1, 156),
            (4, 1, 164),
        ] {
            bytes[56 + index * 8..60 + index * 8].copy_from_slice(&count.to_le_bytes());
            bytes[60 + index * 8..64 + index * 8].copy_from_slice(&offset.to_le_bytes());
        }
        for (index, text) in ["LOwner;", "I", "field", "V", "method"]
            .into_iter()
            .enumerate()
        {
            let offset = bytes.len() as u32;
            bytes[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        for (index, string) in [0_u32, 1, 3].into_iter().enumerate() {
            bytes[132 + index * 4..136 + index * 4].copy_from_slice(&string.to_le_bytes());
        }
        bytes[144..148].copy_from_slice(&3_u32.to_le_bytes());
        bytes[148..152].copy_from_slice(&2_u32.to_le_bytes());
        bytes[158..160].copy_from_slice(&1_u16.to_le_bytes());
        bytes[160..164].copy_from_slice(&2_u32.to_le_bytes());
        bytes[168..172].copy_from_slice(&4_u32.to_le_bytes());
        let size = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&size.to_le_bytes());
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(
            dex.field_reference(0).unwrap(),
            MemberReference {
                owner: "LOwner;".into(),
                name: "field".into(),
                descriptor: "I".into()
            }
        );
        assert_eq!(
            dex.method_reference(0).unwrap(),
            MemberReference {
                owner: "LOwner;".into(),
                name: "method".into(),
                descriptor: "()V".into()
            }
        );
        assert_eq!(dex.type_descriptor(0).unwrap(), "LOwner;");
        assert_eq!(dex.type_descriptor(1).unwrap(), "I");
        assert!(dex.type_descriptor(3).is_err());
        assert!(dex.method_reference(1).is_err());
        assert!(dex.field_reference(1).is_err());
        bytes[168..172].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Dex::parse(&bytes).unwrap().method_reference(0).is_err());
    }

    #[test]
    fn mutf8_preserves_null_and_surrogate_units() {
        let bytes = string_fixture(&[3, 0xc0, 0x80, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80, 0]);
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.string_units(0).unwrap(), [0, 0xd83d, 0xde00]);
        let bytes = string_fixture(&[1, 0xed, 0xa0, 0x80, 0]);
        let dex = Dex::parse(&bytes).unwrap();
        assert_eq!(dex.string_units(0).unwrap(), [0xd800]);
        assert!(dex.string(0).is_err()); // Rust text conversion must not silently replace it.
    }
    #[test]
    fn malformed_lengths_encodings_and_truncation_are_rejected() {
        for encoded in [
            vec![2, b'a', 0],
            vec![0, b'a', 0],
            vec![1, 0xc1, 0x81, 0],
            vec![1, 0xe0, 0x80, 0x80, 0],
            vec![1, 0xf0, 0x90, 0x80, 0x80, 0],
            vec![1, 0xc2],
        ] {
            let bytes = string_fixture(&encoded);
            assert!(Dex::parse(&bytes).unwrap().string_units(0).is_err());
        }
    }
    #[test]
    fn invalid_headers_and_table_ranges_are_rejected_without_panics() {
        for size in 0..112 {
            assert!(Dex::parse(&vec![0; size]).is_err());
        }
        let mut bytes = header(112);
        bytes[4..7].copy_from_slice(b"041");
        assert!(Dex::parse(&bytes).is_err());
        bytes[4..7].copy_from_slice(b"039");
        bytes[56..60].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Dex::parse(&bytes).is_err());
        bytes[56..60].copy_from_slice(&1_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Dex::parse(&bytes).is_err());
    }
    #[test]
    fn uleb_bounds_and_code_ranges_are_checked() {
        for bytes in [&[0xff, 0xff, 0xff, 0xff, 0x10][..], &[0x80][..]] {
            let dex = Dex {
                bytes,
                tables: [(0, 0); 6],
            };
            assert!(dex.uleb(&mut 0).is_err());
        }
        let bytes = [0xff, 0xff, 0xff, 0xff, 15];
        assert_eq!(
            Dex {
                bytes: &bytes,
                tables: [(0, 0); 6]
            }
            .uleb(&mut 0)
            .unwrap(),
            u32::MAX
        );
        let dex = Dex {
            bytes: &[0; 16],
            tables: [(0, 0); 6],
        };
        assert!(dex.code(usize::MAX - 3).is_err());
        assert!(dex.code(4).is_err());
    }
}
