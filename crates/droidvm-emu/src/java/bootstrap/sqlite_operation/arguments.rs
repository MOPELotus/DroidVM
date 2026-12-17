//! Android 16 SQLiteConnection.java:1682–1696,1952,2003–2024.
//! One string (or null) argument, held by reference in the guest list.
use super::{assign, Engine, Error, MemberReference, Value, OP};
use crate::java::{array_list, bytecode::Returned};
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

pub(super) fn append(e: &mut Engine, op: u64, value: u64) -> Result<(), Error> {
    let mut id = list(e, op)?;
    if id == 0 {
        id = array_list::new(e)?;
        assign(e, op, OP, "mBindArgs", LIST, Value::Reference(id))?;
    }
    array_list::append(e, id, value)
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
