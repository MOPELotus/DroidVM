//! Android 16 `StackTraceElement` conversion and common-suffix rendering.
use super::{arrays, unsupported, Engine, Error, STACK, THROWABLE};
use crate::java::{constructors, instances, values::Value};
use std::fmt::Write;

const ELEMENT: &str = "java/lang/StackTraceElement";
const STRING: &str = "Ljava/lang/String;";

#[derive(PartialEq, Eq)]
pub(super) struct Element {
    class: String,
    method: String,
    file: Option<String>,
    line: i32,
}

impl Element {
    fn resolve(e: &Engine, id: u64, pc: u64, mirror: u64) -> Result<Self, Error> {
        let key = e
            .java_methods
            .trace_ids
            .iter()
            .find_map(|(key, &value)| (value == id).then_some(key))
            .ok_or_else(unsupported)?;
        if e.classes.get(&key.class) != Some(&mirror) {
            return Err(unsupported());
        }
        let pc = i32::try_from(pc).map_err(|_| unsupported())?;
        let class = e
            .java_methods
            .classes
            .get(&key.class)
            .ok_or_else(unsupported)?;
        let position = match &class.source {
            Some(source) => source
                .dex()?
                .source_position(
                    &class.definition.name,
                    &key.name,
                    &key.descriptor,
                    pc as u32,
                )
                .map_err(|err| Error::InvalidJavaMethod(err.to_string()))?,
            None => None,
        };
        let (file, line) = match position {
            None | Some((_, -1)) => (None, pc),
            Some(pos) => pos,
        };
        Ok(Self {
            class: key.class.replace('/', "."),
            method: key.name.clone(),
            file,
            line,
        })
    }

    fn allocate(&self, e: &mut Engine) -> Result<u64, Error> {
        let class = e.new_string(&self.class)?;
        let method = e.new_string(&self.method)?;
        let file = self
            .file
            .as_deref()
            .map(|name| e.new_string(name))
            .transpose()?
            .unwrap_or(0);
        let object = instances::allocate(e, THROWABLE, "Ljava/lang/StackTraceElement;")?;
        constructors::bootstrap(
            e,
            object,
            ELEMENT,
            &[
                ("declaringClass", STRING, Value::Reference(class)),
                ("methodName", STRING, Value::Reference(method)),
                ("fileName", STRING, Value::Reference(file)),
                ("lineNumber", "I", Value::Int(self.line)),
            ],
        )?;
        Ok(object)
    }

    fn read(e: &Engine, id: u64) -> Result<Self, Error> {
        let instance = e.java_instances.values.get(&id).ok_or_else(unsupported)?;
        if instance.class != ELEMENT || instance.construction != instances::Construction::Complete {
            return Err(unsupported());
        }
        let field = |name: &str, ty: &str| {
            instance
                .fields
                .get(&(ELEMENT.into(), name.into(), ty.into()))
                .ok_or_else(unsupported)
        };
        let string = |name| -> Result<Option<String>, Error> {
            let Value::Reference(value) = *field(name, STRING)? else {
                return Err(unsupported());
            };
            if value == 0 {
                return Ok(None);
            }
            let units = crate::strings::contents(e, value)?;
            Ok(Some(
                char::decode_utf16(units.iter().copied())
                    .map(|ch| ch.unwrap_or('?'))
                    .collect(),
            ))
        };
        let Value::Int(line) = *field("lineNumber", "I")? else {
            return Err(unsupported());
        };
        Ok(Self {
            class: string("declaringClass")?.ok_or_else(unsupported)?,
            method: string("methodName")?.ok_or_else(unsupported)?,
            file: string("fileName")?,
            line,
        })
    }
}

pub(super) fn convert(e: &mut Engine, trace: u64) -> Result<u64, Error> {
    let frames = resolve_trace(e, trace)?;
    let result = arrays::allocate(e, THROWABLE, STACK, frames.len() as i32)?;
    for (index, frame) in frames.into_iter().enumerate() {
        let object = frame.allocate(e)?;
        arrays::put_reference(e, result, index as i32, object)?;
    }
    Ok(result)
}

pub(super) fn resolve_trace(e: &Engine, trace: u64) -> Result<Vec<Element>, Error> {
    let depth = arrays::length(e, trace)?
        .checked_sub(1)
        .filter(|n| *n <= 128)
        .ok_or_else(unsupported)?;
    let data = arrays::get_reference(e, trace, 0)?;
    if arrays::descriptor(e, data) != Some("[J") || arrays::length(e, data)? != depth * 2 {
        return Err(unsupported());
    }
    let depth = depth as i32;
    let mut frames = Vec::new();
    for index in 0..depth {
        let slot = |i| -> Result<u64, Error> {
            let bytes = arrays::element(e, data, i)?.1;
            Ok(u64::from_le_bytes(
                bytes.try_into().map_err(|_| unsupported())?,
            ))
        };
        let mirror = arrays::get_reference(e, trace, index + 1)?;
        let frame = Element::resolve(e, slot(index)?, slot(depth + index)?, mirror)?;
        frames.push(frame);
    }
    Ok(frames)
}

pub(super) fn append(
    e: &Engine,
    stack: u64,
    enclosing: &[Element],
    text: &mut String,
) -> Result<Vec<Element>, Error> {
    if stack == 0 {
        return Ok(Vec::new());
    }
    if arrays::descriptor(e, stack) != Some(STACK) {
        return Err(unsupported());
    }
    let count = i32::try_from(arrays::length(e, stack)?).map_err(|_| unsupported())?;
    let frames = (0..count)
        .map(|i| Element::read(e, arrays::get_reference(e, stack, i)?))
        .collect::<Result<Vec<_>, Error>>()?;
    append_frames(&frames, enclosing, text);
    Ok(frames)
}

pub(super) fn append_frames(frames: &[Element], enclosing: &[Element], text: &mut String) {
    let common = frames
        .iter()
        .rev()
        .zip(enclosing.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    for frame in &frames[..frames.len() - common] {
        write!(text, "\tat {}.{}(", frame.class, frame.method).unwrap();
        if frame.line == -2 {
            text.push_str("Native Method");
        } else {
            text.push_str(frame.file.as_deref().unwrap_or("Unknown Source"));
            if frame.line >= 0 {
                write!(text, ":{}", frame.line).unwrap();
            }
        }
        text.push_str(")\n");
    }
    if common > 0 {
        writeln!(text, "\t... {common} more").unwrap();
    }
}
