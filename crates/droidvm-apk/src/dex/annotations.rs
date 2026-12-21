//! Class-level DEX annotation sets. Unrelated member sets stay lazy.
use super::{invalid, ApkError, Dex};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
    Build,
    Runtime,
    System,
}

#[derive(Debug)]
pub struct Annotation {
    pub descriptor: String,
    pub elements: BTreeMap<String, AnnotationValue>,
}

#[derive(Debug)]
pub enum AnnotationValue {
    Boolean(bool),
    Nested(Annotation),
    /// A well-framed value outside the supported reflection result types.
    Other,
}

struct Reader<'a, 'd> {
    dex: &'a Dex<'d>,
    remaining: usize,
    names: usize,
}

impl Dex<'_> {
    /// Read one visibility from the class definition, without decoding methods.
    /// Missing definitions are errors, distinct from an empty annotation set.
    pub fn class_annotations(
        &self,
        owner: &str,
        visibility: Visibility,
    ) -> Result<Vec<Annotation>, ApkError> {
        for index in 0..self.class_count() {
            let (offset, _, name) = self.class_header(index)?;
            if name == owner {
                let directory = self.u32(offset + 20)? as usize;
                return Reader {
                    dex: self,
                    remaining: 65536,
                    names: 1 << 20,
                }
                .read(directory, visibility);
            }
        }
        Err(invalid())
    }
}

impl Reader<'_, '_> {
    fn read(&mut self, dir: usize, visibility: Visibility) -> Result<Vec<Annotation>, ApkError> {
        let d = self.dex;
        let mut found = Vec::new();
        if dir == 0 {
            return Ok(found);
        }
        if dir < 112 || dir % 4 != 0 {
            return Err(invalid());
        }
        d.slice(dir, 16)?;
        let mut pos = dir + 16;
        for i in 1..=3 {
            let count = d.u32(dir + i * 4)? as usize;
            let size = count.checked_mul(8).ok_or_else(invalid)?;
            d.slice(pos, size)?;
            pos += size;
        }
        let set = d.u32(dir)? as usize;
        if set == 0 {
            return Ok(found);
        }
        if set < 112 || set % 4 != 0 {
            return Err(invalid());
        }
        let count = d.u32(set)? as usize;
        if count > self.remaining {
            return Err(invalid());
        }
        d.slice(set + 4, count * 4)?;
        let mut last = None;
        for i in 0..count {
            let item = d.u32(set + 4 + i * 4)? as usize;
            if item < 112 {
                return Err(invalid());
            }
            let kind = match d.slice(item, 1)?[0] {
                0 => Visibility::Build,
                1 => Visibility::Runtime,
                2 => Visibility::System,
                _ => return Err(invalid()),
            };
            let mut cursor = item + 1;
            let ty = d.uleb(&mut cursor)? as usize;
            if last.is_some_and(|prev| prev >= ty) || ty >= d.tables[1].0 {
                return Err(invalid());
            }
            last = Some(ty);
            if kind == visibility {
                found.push(self.annotation(ty, &mut cursor, 0)?);
            }
        }
        Ok(found)
    }

    fn name(&mut self, index: usize) -> Result<String, ApkError> {
        let name = self.dex.string(index)?;
        self.names = self.names.checked_sub(name.len()).ok_or_else(invalid)?;
        Ok(name)
    }

    fn annotation(
        &mut self,
        ty: usize,
        cursor: &mut usize,
        depth: usize,
    ) -> Result<Annotation, ApkError> {
        let d = self.dex;
        let descriptor = self.name(d.u32(d.entry(1, ty, 4)?)? as usize)?;
        if !descriptor.starts_with('L') || !descriptor.ends_with(';') || descriptor.len() < 3 {
            return Err(invalid());
        }
        let size = d.uleb(cursor)? as usize;
        if size > self.remaining {
            return Err(invalid());
        }
        let mut elements = BTreeMap::new();
        let mut last = None;
        for _ in 0..size {
            let index = d.uleb(cursor)? as usize;
            if last.is_some_and(|prev| prev >= index) {
                return Err(invalid());
            }
            last = Some(index);
            let name = self.name(index)?;
            if elements
                .insert(name, self.value(cursor, depth + 1)?)
                .is_some()
            {
                return Err(invalid());
            }
        }
        Ok(Annotation {
            descriptor,
            elements,
        })
    }

    fn value(&mut self, cursor: &mut usize, depth: usize) -> Result<AnnotationValue, ApkError> {
        if depth > 32 {
            return Err(invalid());
        }
        self.remaining = self.remaining.checked_sub(1).ok_or_else(invalid)?;
        let d = self.dex;
        let header = d.slice(*cursor, 1)?[0];
        *cursor += 1;
        let (kind, arg) = (header & 31, header >> 5);
        match kind {
            0x1f if arg <= 1 => return Ok(AnnotationValue::Boolean(arg == 1)),
            0x1e if arg == 0 => {}
            0x1d if arg == 0 => {
                let ty = d.uleb(cursor)? as usize;
                return self
                    .annotation(ty, cursor, depth)
                    .map(AnnotationValue::Nested);
            }
            0x1c if arg == 0 => {
                let size = d.uleb(cursor)? as usize;
                if size > self.remaining {
                    return Err(invalid());
                }
                for _ in 0..size {
                    self.value(cursor, depth + 1)?;
                }
            }
            _ => {
                let max = match kind {
                    0 => 0,
                    2 | 3 => 1,
                    4 | 0x10 | 0x15..=0x1b => 3,
                    6 | 0x11 => 7,
                    _ => return Err(invalid()),
                };
                if arg > max {
                    return Err(invalid());
                }
                let size = usize::from(arg) + 1;
                let bytes = d.slice(*cursor, size)?;
                *cursor += size;
                let table = match kind {
                    0x15 => Some(2),
                    0x17 => Some(0),
                    0x18 => Some(1),
                    0x19 | 0x1b => Some(3),
                    0x1a => Some(4),
                    _ => None,
                };
                if let Some(table) = table {
                    let index = bytes
                        .iter()
                        .rev()
                        .fold(0usize, |n, b| (n << 8) | usize::from(*b));
                    if index >= d.tables[table].0 {
                        return Err(invalid());
                    }
                }
            }
        }
        Ok(AnnotationValue::Other)
    }
}
