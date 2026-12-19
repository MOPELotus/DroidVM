//! Android 16 UriMatcher.java:222–274.
use super::{
    array_list, arrays, field, invalid, reference, strings, throwable, Engine, Error, Value, LIST,
    STRING,
};
use crate::java::bootstrap::uri;

fn number(e: &Engine, id: u64, name: &str) -> Result<i32, Error> {
    match field(e, id, name, "I")? {
        Value::Int(n) => Ok(*n),
        _ => Err(invalid()),
    }
}
fn null(e: &mut Engine) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: throwable::throw_null(e)?,
    })
}

fn accepts(e: &mut Engine, node: u64, part: u64) -> Result<bool, Error> {
    match number(e, node, "mWhich")? {
        0 => {
            let text = reference(e, node, "mText", STRING)?;
            if text == 0 {
                return Err(null(e)?);
            }
            Ok(part != 0 && strings::contents(e, text)? == strings::contents(e, part)?)
        }
        1 => {
            if part == 0 {
                return Err(null(e)?);
            }
            Ok(strings::contents(e, part)?
                .iter()
                .all(|c| (48..=57).contains(c)))
        }
        2 => Ok(true),
        _ => Ok(false),
    }
}

// At each depth the first matching sibling wins. A later mismatch does not
// backtrack to an earlier wildcard or search the remaining siblings.
pub(super) fn resolve(e: &mut Engine, root: u64, id: u64) -> Result<i32, Error> {
    if id == 0 {
        return Err(null(e)?);
    }
    if !e.java_instances.values.get(&id).is_some_and(|v| {
        matches!(
            v.class.as_str(),
            "android/net/Uri$StringUri" | "android/net/Uri$HierarchicalUri"
        ) && v.construction == super::Construction::Complete
    }) {
        return Err(Error::JavaLinkingUnavailable(
            "UriMatcher custom Uri accessors".into(),
        ));
    }
    let segments = uri::path_segments(e, id)?;
    let count = uri::segment_count(e, segments)?;
    let authority = uri::authority(e, id)?;
    if count == 0 && authority == 0 {
        return number(e, root, "mCode");
    }
    let mut node = root;
    for i in -1..count {
        let part = if i < 0 {
            authority
        } else {
            uri::segment_at(e, segments, i)?
        };
        let list = reference(e, node, "mChildren", LIST)?;
        if list == 0 {
            break;
        }
        let (items, size) = array_list::indexed_storage(e, list)?;
        let mut next = None;
        for j in 0..size {
            let candidate = arrays::get_reference(e, items, j)?;
            if accepts(e, candidate, part)? {
                next = Some(candidate);
                break;
            }
        }
        let Some(found) = next else { return Ok(-1) };
        node = found;
    }
    number(e, node, "mCode")
}
