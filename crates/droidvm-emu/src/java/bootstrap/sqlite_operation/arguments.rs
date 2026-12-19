//! Android 16 SQLiteConnection.java:1682–1696,1952,2003–2024.
//! Snapshot argument references in the operation list, replacing blobs with the shared empty array.
use super::{assign, Engine, Error, MemberReference, Value, OP};
use crate::java::{array_list, arrays, bytecode::Returned};
const LIST: &str = "Ljava/util/ArrayList;";

fn list(e: &Engine, op: u64) -> Result<u64, Error> {
    match e.java_instances.values[&op]
        .fields
        .get(&(OP.into(), "mBindArgs".into(), LIST.into()))
    {
        Some(&Value::Reference(id)) => Ok(id),
        _ => Err(Error::InvalidJavaField("Operation.mBindArgs".into())),
    }
}

pub(super) fn clear(e: &mut Engine, op: u64) -> Result<(), Error> {
    let id = list(e, op)?;
    if id != 0 {
        let method = MemberReference {
            owner: LIST.into(),
            name: "clear".into(),
            descriptor: "()V".into(),
        };
        if !matches!(
            array_list::invoke(e, OP, &method, id, &[], false)?,
            Some(Returned::Void)
        ) {
            return Err(Error::InvalidJavaMethod("ArrayList.clear".into()));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Single(u64),
    Array(u64),
}
pub(super) fn append(e: &mut Engine, op: u64, input: Input) -> Result<(), Error> {
    let mut id = list(e, op)?;
    if id == 0 {
        id = array_list::new(e)?;
        assign(e, op, OP, "mBindArgs", LIST, Value::Reference(id))?;
    }
    let args = match input {
        Input::Single(value) => return array_list::append(e, id, value),
        Input::Array(id) => id,
    };
    for index in 0..arrays::length(e, args)? {
        let mut value = arrays::get_reference(e, args, index as i32)?;
        if arrays::descriptor(e, value) == Some("[B") {
            let Some(&Value::Reference(empty)) = e.java_methods.classes[super::CONNECTION]
                .fields
                .get(&("EMPTY_BYTE_ARRAY".into(), "[B".into()))
            else {
                return Err(Error::InvalidJavaField("EMPTY_BYTE_ARRAY".into()));
            };
            value = empty;
        }
        array_list::append(e, id, value)?;
    }
    Ok(())
}

pub(super) fn describe(e: &Engine, op: u64, text: &mut Vec<u16>) -> Result<(), Error> {
    // should_log_slow has initialized NoPreloadHolder before describe.
    let holder = "android/database/sqlite/SQLiteDebug$NoPreloadHolder";
    let Some(&Value::Boolean(detailed)) = e.java_methods.classes[holder]
        .fields
        .get(&("DEBUG_LOG_DETAILED".into(), "Z".into()))
    else {
        return Err(Error::InvalidJavaField("DEBUG_LOG_DETAILED".into()));
    };
    if !detailed {
        return Ok(());
    }
    let id = list(e, op)?;
    if id == 0 {
        return Ok(());
    }
    let args = array_list::contents(e, id)?;
    if !args.is_empty() {
        text.extend(", bindArgs=[".encode_utf16());
        for (idx, value) in args.into_iter().enumerate() {
            if idx != 0 {
                text.extend(", ".encode_utf16());
            }
            if value == 0 {
                text.extend("null".encode_utf16());
            } else if arrays::descriptor(e, value) == Some("[B") {
                text.extend("<byte[]>".encode_utf16());
            } else if !crate::strings::is_string(e, value) {
                let obj = e.java_instances.values.get(&value).ok_or_else(|| {
                    Error::InvalidJavaObject("invalid SQLite bind argument".into())
                })?;
                let descriptor = match obj.class.as_str() {
                    "java/lang/Integer" => "I",
                    "java/lang/Long" => "J",
                    "java/lang/Boolean" => "Z",
                    _ => {
                        return Err(Error::JavaLinkingUnavailable(
                            "SQLite operation bind argument toString".into(),
                        ))
                    }
                };
                let rendered =
                    match obj
                        .fields
                        .get(&(obj.class.clone(), "value".into(), descriptor.into()))
                    {
                        Some(Value::Int(n)) => n.to_string(),
                        Some(Value::Long(n)) => n.to_string(),
                        Some(Value::Boolean(v)) => v.to_string(),
                        _ => return Err(Error::InvalidJavaField("value".into())),
                    };
                text.extend(rendered.encode_utf16());
            } else {
                text.push(34);
                text.extend_from_slice(&crate::strings::contents(e, value)?);
                text.push(34);
            }
        }
        text.push(93);
    }
    Ok(())
}
