//! Android 16 Uri.java:240,296,388,615–637,725–727,1265–1280,1286–1294,
//! 1318–1342,2179–2188. A `StringUri` keeps the original string unchanged.
use super::{
    assign, builder,
    components::{field, part, RAW},
    sentinel, Engine, Error, Value, BASE, EMPTY, HIER, PART_T, STRING, URI,
};
use crate::java::{bootstrap::new_default, builder as strings};

pub(super) fn encoded(e: &mut Engine, id: u64, path: bool) -> Result<u64, Error> {
    let p = part(e, id, path)?;
    if !path {
        return builder::encoded(e, p);
    }
    let raw = field(e, p, BASE, "encoded", STRING)?;
    if raw == sentinel(e)? {
        return Err(Error::JavaLinkingUnavailable(
            "decoded PathPart encoding".into(),
        ));
    }
    Ok(raw)
}

fn suffix(e: &mut Engine, id: u64, out: u64, name: &str, separator: u8) -> Result<(), Error> {
    let p = field(e, id, HIER, name, PART_T)?;
    if e.java_instances
        .values
        .get(&p)
        .is_some_and(|o| o.class == EMPTY)
    {
        return Ok(());
    }
    strings::append_char(e, out, u16::from(separator))?;
    let value = builder::encoded(e, p)?;
    strings::append(e, out, value)?;
    Ok(())
}

pub(in crate::java) fn text(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let object = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            o.construction == crate::java::instances::Construction::Complete
                && matches!(o.class.as_str(), RAW | HIER)
        })
        .ok_or_else(|| Error::InvalidJavaObject("incomplete Uri receiver".into()))?;
    if object.class == RAW {
        return field(e, id, RAW, "uriString", STRING);
    }
    let cached = field(e, id, HIER, "uriString", STRING)?;
    if cached != sentinel(e)? {
        return Ok(cached);
    }
    let out = new_default(e, URI, "Ljava/lang/StringBuilder;")?;
    let scheme = field(e, id, HIER, "scheme", STRING)?;
    if scheme != 0 {
        strings::append(e, out, scheme)?;
        strings::append_char(e, out, u16::from(b':'))?;
    }
    let authority = encoded(e, id, false)?;
    if authority != 0 {
        let prefix = e.intern_utf16_string(&[47, 47])?;
        strings::append(e, out, prefix)?;
        strings::append(e, out, authority)?;
    }
    let path = encoded(e, id, true)?;
    if path != 0 {
        strings::append(e, out, path)?;
    }
    suffix(e, id, out, "query", b'?')?;
    suffix(e, id, out, "fragment", b'#')?;
    let result = strings::to_string(e, out)?;
    assign(e, id, HIER, "uriString", STRING, Value::Reference(result))?;
    Ok(result)
}
