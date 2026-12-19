//! Android 16 Uri.java:525–531,603–666,736–815,1113–1136,1162–1178,
//! 1280–1291,2066–2069,2110–2143,2277–2305.
use super::{
    assign, codec::decode, construct, reference, sentinel, Engine, Error, Value, ABSTRACT, BASE,
    HIER, PART, PART_T, PATH, PATH_T, STRING,
};
use crate::strings;
pub(super) const RAW: &str = "android/net/Uri$StringUri";

pub(super) fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
    {
        Some(&Value::Reference(v)) => Ok(v),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}"))),
    }
}

fn scheme_end(e: &mut Engine, id: u64, text: &[u16]) -> Result<usize, Error> {
    let key = (RAW.into(), "cachedSsi".into(), "I".into());
    let Some(Value::Int(ssi)) = e.java_instances.values[&id].fields.get(&key) else {
        return Err(Error::InvalidJavaField("cachedSsi".into()));
    };
    if *ssi != -2 {
        return Ok((*ssi + 1) as usize);
    }
    let ssi = text.iter().position(|c| *c == 58).map_or(-1, |i| i as i32);
    assign(e, id, RAW, "cachedSsi", "I", Value::Int(ssi))?;
    Ok((ssi + 1) as usize)
}

fn slice(text: &[u16], start: usize, path: bool) -> Option<&[u16]> {
    let rest = &text[start..];
    let authority = rest.strip_prefix(&[47, 47]);
    let length = authority.map_or(0, |s| {
        s.iter()
            .position(|c| matches!(c, 47 | 92 | 63 | 35))
            .unwrap_or(s.len())
    });
    if !path {
        return authority.map(|s| &s[..length]);
    }
    if start != 0 && rest.first() != Some(&47) {
        return None;
    }
    let tail = authority.map_or(rest, |s| &s[length..]);
    let end = tail
        .iter()
        .position(|c| matches!(c, 63 | 35))
        .unwrap_or(tail.len());
    Some(&tail[..end])
}

pub(super) fn part(e: &mut Engine, id: u64, path: bool) -> Result<u64, Error> {
    let (name, ty) = if path {
        ("path", PATH_T)
    } else {
        ("authority", PART_T)
    };
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|o| o.class == HIER)
    {
        return field(e, id, HIER, name, ty);
    }
    let cached = field(e, id, RAW, name, ty)?;
    if cached != 0 {
        return Ok(cached);
    }
    let raw = field(e, id, RAW, "uriString", STRING)?;
    let text = strings::contents(e, raw)?;
    let start = scheme_end(e, id, &text)?;
    let encoded = match slice(&text, start, path) {
        None => 0,
        Some(units) if units.len() == text.len() => raw,
        Some(units) => e.new_utf16_string(units)?,
    };
    let result = from_encoded(e, path, encoded)?;
    assign(e, id, RAW, name, ty, Value::Reference(result))?;
    Ok(result)
}

pub(in crate::java) fn authority(e: &mut Engine, id: u64) -> Result<u64, Error> {
    decoded(e, id, false)
}

pub(super) fn decoded(e: &mut Engine, id: u64, path: bool) -> Result<u64, Error> {
    let p = part(e, id, path)?;
    let cached = field(e, p, BASE, "decoded", STRING)?;
    if cached != sentinel(e)? {
        return Ok(cached);
    }
    let encoded = field(e, p, BASE, "encoded", STRING)?;
    let result = if encoded == 0 {
        0
    } else {
        decode(e, &strings::contents(e, encoded)?)?
    };
    assign(e, p, BASE, "decoded", STRING, Value::Reference(result))?;
    Ok(result)
}

pub(super) fn host(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let cached = field(e, id, ABSTRACT, "host", STRING)?;
    if cached != sentinel(e)? {
        return Ok(cached);
    }
    let p = part(e, id, false)?;
    let encoded = super::builder::encoded(e, p)?;
    let value = if encoded == 0 {
        0
    } else {
        let text = strings::contents(e, encoded)?;
        let start = text.iter().rposition(|c| *c == 64).map_or(0, |i| i + 1);
        let end = text
            .iter()
            .rposition(|c| !(48..=57).contains(c))
            .filter(|i| text[*i] == 58)
            .unwrap_or(text.len());
        decode(e, &text[start..end])?
    };
    assign(e, id, ABSTRACT, "host", STRING, Value::Reference(value))?;
    Ok(value)
}

pub(super) fn from_encoded(e: &mut Engine, path: bool, encoded: u64) -> Result<u64, Error> {
    let (kind, ty) = if path { (PATH, PATH_T) } else { (PART, PART_T) };
    if encoded == 0 {
        return reference(e, kind, "NULL", ty);
    }
    if strings::contents(e, encoded)?.is_empty() {
        return reference(e, kind, "EMPTY", ty);
    }
    let pending = sentinel(e)?;
    construct(e, &[BASE, kind], |e, p, class| {
        if class == BASE {
            assign(e, p, BASE, "encoded", STRING, Value::Reference(encoded))?;
            assign(e, p, BASE, "decoded", STRING, Value::Reference(pending))?;
        }
        Ok(())
    })
}
