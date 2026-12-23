//! Android 16 libcore String.java. Indices and comparisons use UTF-16 units.
use super::{invalid, Dispatch, Engine, Error, MemberReference, Register, Returned};
use crate::java::{assignability, builder, constructors::throwable};
use crate::strings;
use Register::{Reference, Word};

fn reference(e: &mut Engine, arg: Register) -> Result<u64, Error> {
    match arg {
        Reference(0) | Word(0) => Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        }),
        Reference(id) => Ok(id),
        _ => Err(invalid("expected String method reference argument")),
    }
}

fn search(text: &[u16], needle: &[u16], from: i32, reverse: bool) -> i32 {
    if reverse && from < 0 {
        return -1;
    }
    let start = from.max(0) as usize;
    if needle.is_empty() {
        return start.min(text.len()) as i32;
    }
    let index = if reverse {
        let end = text.len().min(start + needle.len());
        text[..end].windows(needle.len()).rposition(|w| w == needle)
    } else {
        text.windows(needle.len())
            .enumerate()
            .skip(start)
            .find_map(|(i, w)| (w == needle).then_some(i))
    };
    index.map_or(-1, |i| i as i32)
}

fn index(
    e: &mut Engine,
    target: &MemberReference,
    text: &[u16],
    args: &[Register],
) -> Result<i32, Error> {
    let reverse = target.name == "lastIndexOf";
    let (arg, from) = match args {
        [arg] => (*arg, if reverse { text.len() as i32 } else { 0 }),
        [arg, Word(from)] => (*arg, *from as i32),
        _ => return Err(invalid("invalid String search arguments")),
    };
    if target.descriptor.starts_with("(I") {
        let Word(code) = arg else {
            return Err(invalid("expected code point"));
        };
        if code <= 0xffff {
            return Ok(search(text, &[code as u16], from, reverse));
        }
        let Some(c) = char::from_u32(code) else {
            return Ok(-1);
        };
        return Ok(search(text, c.encode_utf16(&mut [0; 2]), from, reverse));
    }
    let id = reference(e, arg)?;
    Ok(search(text, &strings::contents(e, id)?, from, reverse))
}

// String.java:1528–1560 uses simple upper then lower mappings, one char at
// a time. Keep isolated surrogates and mappings added after Android 16 intact.
pub(super) fn fold(unit: u16) -> u16 {
    if matches!(
        unit,
        0xa7ce | 0xa7d2 | 0xa7d4 | 0xa7dd | 0xa7e2 | 0xab6c | 0xab6d
    ) {
        return unit;
    }
    let Some(ch) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut upper = ch.to_uppercase();
    let first = upper.next().unwrap();
    let simple = if upper.next().is_some() { ch } else { first };
    simple.to_lowercase().next().unwrap() as u16
}

fn compare(left: &[u16], right: &[u16], ignore_case: bool) -> i32 {
    for (&a, &b) in left.iter().zip(right) {
        if a != b {
            let (a, b) = if ignore_case {
                (fold(a), fold(b))
            } else {
                (a, b)
            };
            if a != b {
                return i32::from(a) - i32::from(b);
            }
        }
    }
    left.len() as i32 - right.len() as i32
}

fn code_point_at(units: &[u16], index: usize) -> u32 {
    let first = units[index];
    if (0xd800..=0xdbff).contains(&first)
        && units
            .get(index + 1)
            .is_some_and(|second| (0xdc00..=0xdfff).contains(second))
    {
        0x1_0000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(units[index + 1]) - 0xdc00)
    } else {
        u32::from(first)
    }
}

fn string_index_error(e: &mut Engine, message: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: throwable::construct(
            e,
            "java/lang/StringIndexOutOfBoundsException",
            throwable::Message::Text(message),
        )?,
    })
}

fn code_point_count(units: &[u16], begin: usize, end: usize) -> i32 {
    let mut index = begin;
    let mut count = 0;
    while index < end {
        let first = units[index];
        index += 1;
        if (0xd800..=0xdbff).contains(&first)
            && index < end
            && (0xdc00..=0xdfff).contains(&units[index])
        {
            index += 1;
        }
        count += 1;
    }
    count
}

fn offset_by_code_points(units: &[u16], index: usize, offset: i32) -> Option<usize> {
    let mut index = index;
    if offset >= 0 {
        for _ in 0..offset {
            if index >= units.len() {
                return None;
            }
            let first = units[index];
            index += 1;
            if (0xd800..=0xdbff).contains(&first)
                && units
                    .get(index)
                    .is_some_and(|second| (0xdc00..=0xdfff).contains(second))
            {
                index += 1;
            }
        }
    } else {
        for _ in offset..0 {
            if index == 0 {
                return None;
            }
            index -= 1;
            if (0xdc00..=0xdfff).contains(&units[index])
                && index > 0
                && (0xd800..=0xdbff).contains(&units[index - 1])
            {
                index -= 1;
            }
        }
    }
    Some(index)
}

fn code_point_method(
    e: &mut Engine,
    name: &str,
    text: &[u16],
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if let ("codePointAt" | "codePointBefore", [Word(index)]) = (name, args) {
        let index = *index as i32;
        let length = text.len() as i32;
        if name == "codePointAt" {
            if index < 0 || index >= length {
                return Err(string_index_error(e, &format!("index {index} out of range"))?);
            }
            return Ok(Some(Returned::Word(code_point_at(text, index as usize))));
        }
        if index <= 0 || index > length {
            return Err(string_index_error(e, &format!("index {index} out of range"))?);
        }
        let last = text[index as usize - 1];
        let point = if (0xdc00..=0xdfff).contains(&last)
            && index > 1
            && (0xd800..=0xdbff).contains(&text[index as usize - 2])
        {
            code_point_at(text, index as usize - 2)
        } else {
            u32::from(last)
        };
        return Ok(Some(Returned::Word(point)));
    }
    if let ("codePointCount", [Word(begin), Word(end)]) = (name, args) {
        let (begin, end) = (*begin as i32, *end as i32);
        if begin < 0 || begin > end || end as usize > text.len() {
            return Err(string_index_error(
                e,
                &format!("begin {begin}, end {end}, length {}", text.len()),
            )?);
        }
        return Ok(Some(Returned::Word(
            code_point_count(text, begin as usize, end as usize) as u32,
        )));
    }
    if let ("offsetByCodePoints", [Word(index), Word(offset)]) = (name, args) {
        let (index, offset) = (*index as i32, *offset as i32);
        if index < 0 || index as usize > text.len() {
            return Err(string_index_error(e, &format!("index {index} out of range"))?);
        }
        let Some(result) = offset_by_code_points(text, index as usize, offset) else {
            return Err(string_index_error(
                e,
                &format!("index {index} offset {offset} out of range"),
            )?);
        };
        return Ok(Some(Returned::Word(result as u32)));
    }
    Ok(None)
}

fn sequence_word(
    e: &mut Engine,
    name: &str,
    descriptor: &str,
    args: &[Register],
) -> Result<u32, Error> {
    let method = MemberReference {
        owner: "Ljava/lang/CharSequence;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let frame = super::super::native_virtual::managed(
        e,
        "java/lang/String",
        &method,
        args,
        Dispatch::Interface,
    )?;
    match super::super::execute_entry(frame, Some(e))? {
        Returned::Word(n) => Ok(n),
        _ => Err(invalid("unexpected CharSequence method result")),
    }
}

fn sequence(e: &mut Engine, text: &[u16], id: u64, contains: bool) -> Result<bool, Error> {
    if !assignability::reference(e, id, "Ljava/lang/CharSequence;")? {
        return Err(invalid("expected CharSequence"));
    }
    if contains {
        let string = builder::object_string(e, id)?;
        let string = reference(e, Reference(string))?;
        return Ok(search(text, &strings::contents(e, string)?, 0, false) >= 0);
    }
    if strings::is_string(e, id) {
        return Ok(text == strings::contents(e, id)?.as_ref());
    }
    if let Some(owner @ (builder::OWNER | builder::BUFFER)) =
        e.java_instances.values.get(&id).map(|o| o.class.as_str())
    {
        return Ok(text == builder::units(e, id, owner)?);
    }
    let len = sequence_word(e, "length", "()I", &[Reference(id)])?;
    if len as usize != text.len() {
        return Ok(false);
    }
    for (i, &unit) in text.iter().enumerate() {
        if sequence_word(e, "charAt", "(I)C", &[Reference(id), Word(i as u32)])? != u32::from(unit)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    text: &[u16],
    args: &[Register],
) -> Result<Returned, Error> {
    let name = target.name.as_str();
    if matches!(
        (name, target.descriptor.as_str()),
        ("codePoints", "()Ljava/util/stream/IntStream;")
            | ("getBytes", "(Ljava/lang/String;)[B")
            | ("matches", "(Ljava/lang/String;)Z")
            | ("replaceAll" | "replaceFirst", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;")
            | ("replace", "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;")
            | ("toLowerCase" | "toUpperCase", "()Ljava/lang/String;" | "(Ljava/util/Locale;)Ljava/lang/String;")
    ) {
        return Err(Error::JavaLinkingUnavailable(format!(
            "String.{name}{} unavailable",
            target.descriptor
        )));
    }
    if let Some(result) = code_point_method(e, name, text, args)? {
        return Ok(result);
    }
    match (name, args) {
        ("intern", []) => return strings::intern_object(e, receiver).map(Returned::Reference),
        ("indexOf" | "lastIndexOf", _) => {
            return Ok(Returned::Word(index(e, target, text, args)? as u32))
        }
        ("equalsIgnoreCase", [Reference(0) | Word(0)]) => return Ok(Returned::Word(0)),
        _ => {}
    }
    let [arg] = args else {
        return Err(invalid("unsupported String invocation arguments"));
    };
    let id = reference(e, *arg)?;
    if target.descriptor == "(Ljava/lang/StringBuffer;)Z"
        && !assignability::reference(e, id, "Ljava/lang/StringBuffer;")?
    {
        return Err(invalid("expected StringBuffer"));
    }
    if matches!(name, "contains" | "contentEquals") {
        return Ok(Returned::Word(u32::from(sequence(
            e,
            text,
            id,
            name == "contains",
        )?)));
    }
    let other = strings::contents(e, id)?;
    match name {
        "compareTo" | "compareToIgnoreCase" => {
            Ok(Returned::Word(
                compare(text, &other, name != "compareTo") as u32
            ))
        }
        "equalsIgnoreCase" => Ok(Returned::Word(u32::from(compare(text, &other, true) == 0))),
        "concat" if other.is_empty() => Ok(Returned::Reference(receiver)),
        "concat" => {
            if text.len() + other.len() > strings::MAX_UNITS {
                return Err(Error::InvalidJavaString(
                    "concat exceeds VM string limit".into(),
                ));
            }
            strings::create(e, &[text, &other].concat()).map(Returned::Reference)
        }
        _ => Err(invalid("unsupported String invocation arguments")),
    }
}

#[test]
fn case_mapping_matches_android_16_icu_for_all_utf16_units() {
    use sha2::{Digest, Sha256};
    // SHA-256 of little-endian lower(upper(unit)), using UnicodeData.txt
    // columns 12 and 13 (zero based) from external/icu android-16.0.0_r1.
    let mut digest = Sha256::new();
    for unit in 0..=u16::MAX {
        digest.update(fold(unit).to_le_bytes());
    }
    assert_eq!(
        format!("{:x}", digest.finalize()),
        "a56b2a8417a0958cc087bb22e505d7c058f3c25977c81357c6458eaa241d7018"
    );
}
