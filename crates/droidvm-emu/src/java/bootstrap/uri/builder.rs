//! Android 16 Uri.java:1184–1211,1370–1479,1571–1599,1883–1976,2046–2147,2236–2271.
use super::{
    arrays, assign, classes,
    components::{field, from_encoded},
    construct, hierarchy, reference, sentinel, Engine, Error, Value, ABSTRACT, BASE, HIER, PART,
    PART_T, PATH, PATH_T, STRING, URI,
};
use crate::{
    java::{
        bytecode::{Register, Returned},
        instances::Construction,
    },
    strings,
};
use droidvm_apk::dex::Method;

#[cfg(test)]
mod tests;

const OWNER: &str = "android/net/Uri$Builder";
const SET: &str = "(Ljava/lang/String;)Landroid/net/Uri$Builder;";

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("scheme", SET),
        ("authority", SET),
        ("appendPath", SET),
        ("build", "()Landroid/net/Uri;"),
    ]
    .into_iter()
    .filter(move |_| class == OWNER)
    .map(|(name, desc)| Method {
        name: name.into(),
        descriptor: desc.into(),
        access_flags: 1,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !definitions(owner).any(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unverified Uri.Builder declaration".into(),
        ));
    }
    Ok(true)
}

// Uri.encode(String) keeps allowed ASCII and escapes UTF-8 bytes, including
// ordinary zero bytes. The Java UTF-8 encoder substitutes '?' for lone surrogates.
fn encode(e: &mut Engine, text: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, URI, e.current_tid)?;
    if text == 0 {
        return Ok(0);
    }
    let units = strings::contents(e, text)?;
    let allowed = |c: char| c.is_ascii_alphanumeric() || "_-!.~'()*".contains(c);
    if units
        .iter()
        .all(|&c| c < 128 && allowed(char::from(c as u8)))
    {
        return Ok(text);
    }
    let digits = reference(e, URI, "HEX_DIGITS", "[C")?;
    let mut out = Vec::new();
    for ch in char::decode_utf16(units.iter().copied()) {
        let ch = ch.unwrap_or('?');
        if allowed(ch) {
            out.push(ch as u16);
            continue;
        }
        for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
            out.push(u16::from(b'%'));
            out.push(arrays::get_char(e, digits, i32::from(byte >> 4))?);
            out.push(arrays::get_char(e, digits, i32::from(byte & 15))?);
        }
    }
    e.new_utf16_string(&out)
}

// Part.getEncoded, for the authority stored by Builder.authority(String).
pub(super) fn encoded(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let value = field(e, id, BASE, "encoded", STRING)?;
    if value != sentinel(e)? {
        return Ok(value);
    }
    let decoded = field(e, id, BASE, "decoded", STRING)?;
    let result = encode(e, decoded)?;
    assign(e, id, BASE, "encoded", STRING, Value::Reference(result))?;
    Ok(result)
}

fn authority(e: &mut Engine, text: u64) -> Result<u64, Error> {
    if text == 0 || strings::contents(e, text)?.is_empty() {
        return from_encoded(e, false, text);
    }
    let pending = sentinel(e)?;
    construct(e, &[BASE, PART], |e, id, owner| {
        if owner == BASE {
            assign(e, id, BASE, "encoded", STRING, Value::Reference(pending))?;
            assign(e, id, BASE, "decoded", STRING, Value::Reference(text))?;
        }
        Ok(())
    })
}

fn scheme(e: &mut Engine, text: u64) -> Result<u64, Error> {
    if text == 0 {
        return Ok(0);
    }
    let units = strings::contents(e, text)?;
    let mut remaining = units.as_ref();
    let mut out = Vec::new();
    while let Some(i) = remaining.windows(3).position(|w| w == [58, 47, 47]) {
        out.extend_from_slice(&remaining[..i]);
        remaining = &remaining[i + 3..];
    }
    if remaining.len() == units.len() {
        return Ok(text);
    }
    out.extend_from_slice(remaining);
    e.new_utf16_string(&out)
}

fn append(e: &mut Engine, id: u64, text: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, PATH, e.current_tid)?;
    let segment = encode(e, text)?;
    let old = field(e, id, OWNER, "path", PATH_T)?;
    let mut units = Vec::new();
    if old != 0 {
        let raw = field(e, old, BASE, "encoded", STRING)?;
        if raw == sentinel(e)? {
            return Err(Error::JavaLinkingUnavailable("decoded Uri path".into()));
        }
        if raw != 0 {
            units.extend_from_slice(&strings::contents(e, raw)?);
        }
    }
    if units.last() != Some(&47) {
        units.push(47);
    }
    if segment == 0 {
        units.extend("null".encode_utf16());
    } else {
        units.extend_from_slice(&strings::contents(e, segment)?);
    }
    let path = e.new_utf16_string(&units)?;
    from_encoded(e, true, path)
}

fn build(e: &mut Engine, id: u64) -> Result<u64, Error> {
    if field(e, id, OWNER, "opaquePart", PART_T)? != 0 {
        return Err(Error::JavaLinkingUnavailable("opaque Uri.Builder".into()));
    }
    let mut path = field(e, id, OWNER, "path", PATH_T)?;
    if path == 0 || path == reference(e, PATH, "NULL", PATH_T)? {
        path = reference(e, PATH, "EMPTY", PATH_T)?;
    } else {
        // appendPath starts every path with '/' and never removes it.
        let raw = field(e, path, BASE, "encoded", STRING)?;
        if raw == sentinel(e)? || !matches!(strings::contents(e, raw)?.first(), None | Some(47)) {
            return Err(Error::JavaLinkingUnavailable(
                "relative or decoded Uri path".into(),
            ));
        }
    }
    let null = reference(e, PART, "NULL", PART_T)?;
    let scheme = field(e, id, OWNER, "scheme", STRING)?;
    construct(e, &[URI, ABSTRACT, HIER], |e, uri, owner| {
        if owner == ABSTRACT {
            hierarchy(e, uri)?;
        }
        if owner == HIER {
            let pending = sentinel(e)?;
            assign(e, uri, HIER, "uriString", STRING, Value::Reference(pending))?;
            assign(e, uri, HIER, "scheme", STRING, Value::Reference(scheme))?;
            for name in ["authority", "query", "fragment"] {
                let v = field(e, id, OWNER, name, PART_T)?;
                assign(
                    e,
                    uri,
                    HIER,
                    name,
                    PART_T,
                    Value::Reference(if v == 0 { null } else { v }),
                )?;
            }
            assign(e, uri, HIER, "path", PATH_T, Value::Reference(path))?;
        }
        Ok(())
    })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|o| o.class == OWNER && o.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject(
            "invalid Uri.Builder receiver".into(),
        ));
    }
    let input = match (name, args) {
        ("build", []) => return build(e, id).map(Returned::Reference),
        (_, [Register::Reference(v)]) => *v,
        (_, [Register::Word(0)]) => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid Uri.Builder arguments".into(),
            ))
        }
    };
    let (key, ty, value) = match name {
        "scheme" => ("scheme", STRING, scheme(e, input)?),
        "authority" => ("authority", PART_T, authority(e, input)?),
        "appendPath" => ("path", PATH_T, append(e, id, input)?),
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid Uri.Builder method".into(),
            ))
        }
    };
    if key != "scheme" {
        assign(e, id, OWNER, "opaquePart", PART_T, Value::Reference(0))?;
    }
    assign(e, id, OWNER, key, ty, Value::Reference(value))?;
    Ok(Returned::Reference(id))
}
