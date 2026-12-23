//! Android 16 AbstractStringBuilder.java:179–241,543–550,1689–1694,
//! StringBuilder.java:467–475 and String.java:4391–4445.
use super::{arrays, classes, instances::Construction, string_factories, values::Value};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;
#[cfg(test)]
mod object_tests;
#[cfg(test)]
mod tests;

pub(super) const OWNER: &str = "java/lang/StringBuilder";
pub(super) const BUFFER: &str = "java/lang/StringBuffer";
const BASE: &str = "java/lang/AbstractStringBuilder";
const LATIN: &str = "java/lang/StringLatin1";
const UTF: &str = "java/lang/StringUTF16";
pub(super) const INT_APPEND: &str = "(I)Ljava/lang/StringBuilder;";
pub(super) const OBJECT_APPEND: &str = "(Ljava/lang/Object;)Ljava/lang/StringBuilder;";
pub(super) const BOOL_APPEND: &str = "(Z)Ljava/lang/StringBuilder;";
pub(super) const LONG_APPEND: &str = "(J)Ljava/lang/StringBuilder;";
pub(super) const CHAR_APPEND: &str = "(C)Ljava/lang/StringBuilder;";
pub(super) const LENGTH: &str = "()I";
pub(super) const REVERSE: &str = "()Ljava/lang/StringBuilder;";
const METHODS: [(&str, &str); 12] = [
    ("lastIndexOf", "(Ljava/lang/String;)I"),
    ("deleteCharAt", "(I)Ljava/lang/StringBuilder;"),
    ("insert", "(ILjava/lang/String;)Ljava/lang/StringBuilder;"),
    ("append", CHAR_APPEND),
    ("append", LONG_APPEND),
    ("append", BOOL_APPEND),
    ("append", OBJECT_APPEND),
    ("append", INT_APPEND),
    ("append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;"),
    ("toString", "()Ljava/lang/String;"),
    // StringBuilder inherits AbstractStringBuilder.length(), which returns
    // the `count` field, never the backing array's capacity.
    ("length", LENGTH),
    // StringBuilder overrides reverse() only to narrow the return type; the
    // reversal itself is AbstractStringBuilder's.
    ("reverse", REVERSE),
];

const BUFFER_METHODS: [(&str, &str); 3] = [
    ("append", "(Ljava/lang/String;)Ljava/lang/StringBuffer;"),
    ("length", LENGTH),
    ("toString", "()Ljava/lang/String;"),
];

pub(super) fn is_builder(owner: &str) -> bool {
    matches!(owner, OWNER | BUFFER)
}

fn methods(owner: &str) -> &'static [(&'static str, &'static str)] {
    match owner {
        OWNER => &METHODS,
        BUFFER => &BUFFER_METHODS,
        _ => &[],
    }
}

fn flags(owner: &str) -> u32 {
    if owner == BUFFER {
        0x20001
    } else {
        1
    }
}

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    methods(owner)
        .iter()
        .map(move |&(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: flags(owner),
            code: None,
        })
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}
pub(super) fn declared(e: &Engine, class: &str, name: &str, desc: &str) -> Result<bool, Error> {
    if !methods(class).contains(&(name, desc)) {
        return Ok(false);
    }
    let c = e
        .java_methods
        .classes
        .get(class)
        .ok_or_else(|| invalid("missing string builder declaration"))?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || c.definition.access_flags != 17
        || c.definition.parent.as_deref() != Some("Ljava/lang/AbstractStringBuilder;")
        || !c.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags == flags(class)
                && m.code.is_none()
        })
    {
        return Err(invalid("invalid bootstrap StringBuilder declaration"));
    }
    Ok(true)
}
struct Buffer {
    array: u64,
    wide: bool,
    count: usize,
    capacity: usize,
}
fn key(name: &str, desc: &str) -> (String, String, String) {
    (BASE.into(), name.into(), desc.into())
}
fn buffer(e: &Engine, id: u64) -> Result<Buffer, Error> {
    storage(e, id, OWNER)
}

fn storage(e: &Engine, id: u64, owner: &str) -> Result<Buffer, Error> {
    if !is_builder(owner) {
        return Err(invalid("expected StringBuilder or StringBuffer"));
    }
    if owner == BUFFER {
        super::monitor::check_synchronized(e, id)?;
    }
    let fields = &e
        .java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.class == owner
                && (v.construction == Construction::Complete
                    || (v.construction == Construction::Running(e.current_tid)
                        && v.constructed_owners.contains(BASE)))
        })
        .ok_or_else(|| invalid("invalid StringBuilder receiver"))?
        .fields;
    let (
        Some(&Value::Reference(array)),
        Some(&Value::Int(count)),
        Some(&Value::Byte(coder @ 0..=1)),
    ) = (
        fields.get(&key("value", "[B")),
        fields.get(&key("count", "I")),
        fields.get(&key("coder", "B")),
    )
    else {
        return Err(invalid("invalid StringBuilder fields"));
    };
    let bytes = arrays::length(e, array)?;
    let capacity = bytes >> coder;
    if arrays::descriptor(e, array) != Some("[B")
        || capacity << coder != bytes
        || count < 0
        || count as usize > capacity
    {
        return Err(invalid("invalid builder capacity or backing array"));
    }
    Ok(Buffer {
        array,
        wide: coder == 1,
        count: count as usize,
        capacity,
    })
}

pub(super) fn length(e: &Engine, id: u64) -> Result<usize, Error> {
    Ok(buffer(e, id)?.count)
}

/// Android 16 AbstractStringBuilder.java:1527-1543, StringBuilder.java:458-462
/// and StringUTF16.java:1615-1647. Reverses the live code units in place and
/// returns the same builder.
pub(super) fn reverse(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let b = buffer(e, id)?;
    if b.count < 2 {
        return Ok(id);
    }
    if b.wide {
        classes::initialize_engine(e, UTF, e.current_tid)?;
    }
    let data = arrays::byte_slice_mut(e, b.array)?;
    if b.wide {
        reverse_utf16(&mut data[..b.count * 2]);
    } else {
        data[..b.count].reverse();
    }
    Ok(id)
}

fn utf16_unit(data: &[u8], index: usize) -> u16 {
    let offset = index * 2;
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn swap_utf16_units(data: &mut [u8], a: usize, b: usize) {
    data.swap(a * 2, b * 2);
    data.swap(a * 2 + 1, b * 2 + 1);
}

const HIGH_SURROGATE: std::ops::RangeInclusive<u16> = 0xd800..=0xdbff;
const LOW_SURROGATE: std::ops::RangeInclusive<u16> = 0xdc00..=0xdfff;

/// Reverses UTF-16 code units, then repairs every pair the reversal turned
/// into a low surrogate followed by a high surrogate. Unpaired surrogates
/// stay as they are; a reversal may turn an unpaired pair into a valid one.
fn reverse_utf16(data: &mut [u8]) {
    let count = data.len() / 2;
    let mut has_surrogates = false;
    for j in (0..count / 2).rev() {
        let k = count - 1 - j;
        let cj = utf16_unit(data, j);
        let ck = utf16_unit(data, k);
        swap_utf16_units(data, j, k);
        if HIGH_SURROGATE.contains(&cj)
            || LOW_SURROGATE.contains(&cj)
            || HIGH_SURROGATE.contains(&ck)
            || LOW_SURROGATE.contains(&ck)
        {
            has_surrogates = true;
        }
    }
    if !has_surrogates {
        return;
    }
    let mut i = 0;
    while i + 1 < count {
        let c2 = utf16_unit(data, i);
        if LOW_SURROGATE.contains(&c2) && HIGH_SURROGATE.contains(&utf16_unit(data, i + 1)) {
            swap_utf16_units(data, i, i + 1);
            i += 2;
        } else {
            i += 1;
        }
    }
}

fn resize(e: &mut Engine, b: &mut Buffer, capacity: usize, inflate: bool) -> Result<(), Error> {
    let wide = b.wide || inflate;
    let size = capacity << usize::from(wide);
    let id = arrays::allocate(
        e,
        BASE,
        "[B",
        i32::try_from(size).map_err(|_| invalid("builder capacity overflow"))?,
    )?;
    // Arrays.copyOf preserves spare bytes. Inflation copies only live units.
    let from = arrays::primitive_bytes(e, b.array)?;
    let n = if inflate { b.count } else { from.len() };
    let mut copy = Vec::new();
    copy.try_reserve_exact(n)
        .map_err(|_| Error::Allocation("builder array copy".into()))?;
    copy.extend_from_slice(&from[..n]);
    let to = arrays::byte_slice_mut(e, id)?;
    if inflate {
        for (pair, unit) in to.chunks_exact_mut(2).zip(copy) {
            pair[0] = unit;
        }
    } else {
        to[..n].copy_from_slice(&copy);
    }
    b.capacity = capacity;
    b.array = id;
    b.wide = wide;
    Ok(())
}

// Enum.toString returns its declared name. An overriding implementation
// must run on the guest, even if it would return the same text.
fn inherited_enum_name(e: &Engine, object: u64) -> Option<u64> {
    let instance = e.java_instances.values.get(&object)?;
    let class = e.java_methods.classes.get(&instance.class)?;
    let base = e.java_methods.classes.get("java/lang/Enum")?;
    if instance.construction != Construction::Complete
        || class.definition.parent.as_deref() != Some("Ljava/lang/Enum;")
        || class.definition.access_flags & 0x4000 == 0
        || base.source.is_some()
        || base.bootstrap_shape.is_none()
        || !instance.constructed_owners.contains("java/lang/Enum")
        || class
            .definition
            .methods
            .iter()
            .any(|m| m.name == "toString" && m.descriptor == "()Ljava/lang/String;")
    {
        return None;
    }
    let Value::Reference(id) = instance.fields.get(&(
        "java/lang/Enum".into(),
        "name".into(),
        "Ljava/lang/String;".into(),
    ))?
    else {
        return None;
    };
    strings::is_string(e, *id).then_some(*id)
}

// Android 16 StringBuilder.java:178, String.java:4111 and File.java:2140.
// Resolve only exact classes whose toString implementation is known. Obtain
// the complete string before changing the receiver (including self-append).
pub(super) fn append_object(e: &mut Engine, id: u64, object: u64) -> Result<u64, Error> {
    let value = object_string(e, object)?;
    append(e, id, value)
}

pub(super) fn object_string(e: &mut Engine, object: u64) -> Result<u64, Error> {
    let value = if object == 0 || strings::is_string(e, object) {
        object
    } else if let Some(label) = inherited_enum_name(e, object) {
        label
    } else {
        match e
            .java_instances
            .values
            .get(&object)
            .map(|v| v.class.as_str())
        {
            Some("java/io/File") => super::file::path(e, object)?,
            Some("android/net/Uri$StringUri" | "android/net/Uri$HierarchicalUri") => {
                super::bootstrap::uri::text(e, object)?
            }
            Some(OWNER) => to_string(e, object)?,
            Some(BUFFER) => buffer_text(e, object)?,
            _ => super::bytecode::object_text(e, object)?,
        }
    };
    Ok(value)
}

// AbstractStringBuilder.java:1480–1482. Search only live UTF-16 code
// units, including isolated surrogates and overlapping matches.
pub(super) fn last_index_of(e: &mut Engine, id: u64, string: u64) -> Result<i32, Error> {
    let b = buffer(e, id)?;
    if string == 0 {
        return Err(Error::UncaughtJavaException {
            object: super::constructors::throwable::throw_null(e)?,
        });
    }
    let needle = strings::contents(e, string)?;
    let Some(last) = b.count.checked_sub(needle.len()) else {
        return Ok(-1);
    };
    let data = arrays::primitive_bytes(e, b.array)?;
    let unit = |i: usize| {
        if b.wide {
            utf16_unit(data, i)
        } else {
            u16::from(data[i])
        }
    };
    Ok((0..=last)
        .rev()
        .find(|&start| {
            needle
                .iter()
                .enumerate()
                .all(|(i, &u)| unit(start + i) == u)
        })
        .map_or(-1, |i| i as i32))
}

fn bounds(e: &mut Engine, kind: &str, index: i32, count: usize) -> Result<Error, Error> {
    use super::constructors::throwable;
    Ok(Error::UncaughtJavaException {
        object: throwable::construct(
            e,
            "java/lang/StringIndexOutOfBoundsException",
            throwable::Message::Text(&format!("{kind} {index},length {count}")),
        )?,
    })
}

// AbstractStringBuilder.java:937–941 deletes one code unit, even inside a pair.
pub(super) fn delete_char_at(e: &mut Engine, id: u64, index: i32) -> Result<u64, Error> {
    let b = buffer(e, id)?;
    if index < 0 || index as usize >= b.count {
        return Err(bounds(e, "index", index, b.count)?);
    }
    let width = if b.wide { 2 } else { 1 };
    let start = index as usize * width;
    arrays::byte_slice_mut(e, b.array)?.copy_within(start + width..b.count * width, start);
    let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
    fields.insert(key("count", "I"), Value::Int(b.count as i32 - 1));
    Ok(id)
}

pub(super) fn insert(e: &mut Engine, id: u64, offset: i32, string: u64) -> Result<u64, Error> {
    let b = buffer(e, id)?;
    if offset < 0 || offset as usize > b.count {
        return Err(bounds(e, "offset", offset, b.count)?);
    }
    insert_string(e, id, b, offset as usize, string)
}

pub(super) fn append(e: &mut Engine, id: u64, string: u64) -> Result<u64, Error> {
    append_to(e, id, OWNER, string)
}

pub(super) fn append_to(e: &mut Engine, id: u64, owner: &str, string: u64) -> Result<u64, Error> {
    let b = storage(e, id, owner)?;
    if owner == BUFFER {
        set_cache(e, id, 0)?;
    }
    let end = b.count;
    insert_string(e, id, b, end, string)
}

// AbstractStringBuilder.java:1138–1147. Appending inserts at count.
fn insert_string(
    e: &mut Engine,
    id: u64,
    mut b: Buffer,
    offset: usize,
    string: u64,
) -> Result<u64, Error> {
    let content;
    let text: &[u16] = if string == 0 {
        &[110, 117, 108, 108]
    } else {
        content = strings::contents(e, string)?;
        &content
    };

    let end = ensure_capacity(e, &mut b, text.len())?;
    // ART compresses U+0001..U+007f only. append(String) uses the source
    // coder, unlike append(char), which tests Latin-1 representability.
    if !b.wide && text.iter().any(|u| !(1..=127).contains(u)) {
        classes::initialize_engine(e, UTF, e.current_tid)?;
        classes::initialize_engine(e, LATIN, e.current_tid)?;
        let cap = b.capacity;
        resize(e, &mut b, cap, true)?;
    }
    if offset < b.count && !text.is_empty() {
        let width = if b.wide { 2 } else { 1 };
        arrays::byte_slice_mut(e, b.array)?.copy_within(
            offset * width..b.count * width,
            (offset + text.len()) * width,
        );
    }
    write_units(e, id, &b, text, offset, end)
}

// append(char) accepts Latin-1 code units even when an ART String
// with the same contents would require uncompressed storage.
pub(super) fn append_char(e: &mut Engine, id: u64, unit: u16) -> Result<u64, Error> {
    let mut b = buffer(e, id)?;
    let end = ensure_capacity(e, &mut b, 1)?;
    if b.wide {
        classes::initialize_engine(e, UTF, e.current_tid)?;
    } else {
        classes::initialize_engine(e, LATIN, e.current_tid)?;
        if unit > 0xff {
            classes::initialize_engine(e, UTF, e.current_tid)?;
            let cap = b.capacity;
            resize(e, &mut b, cap, true)?;
        }
    }
    write_units(e, id, &b, &[unit], b.count, end)
}

// Android 16 AbstractStringBuilder.java:713–739. Write ASCII directly
// in the existing coder without creating a temporary Java String.
pub(super) fn append_boolean(e: &mut Engine, id: u64, value: bool) -> Result<u64, Error> {
    let mut b = buffer(e, id)?;
    let text: &[u8] = if value { b"true" } else { b"false" };
    let end = ensure_capacity(e, &mut b, text.len())?;
    if b.wide {
        classes::initialize_engine(e, UTF, e.current_tid)?;
    }
    let mut units = [0; 5];
    for (unit, byte) in units.iter_mut().zip(text) {
        *unit = u16::from(*byte);
    }
    write_units(e, id, &b, &units[..text.len()], b.count, end)
}

// Android 16 AbstractStringBuilder.java:782–792. Keep the magnitude
// nonpositive so the signed minimum never needs a positive counterpart.
pub(super) fn append_int(e: &mut Engine, id: u64, value: i32) -> Result<u64, Error> {
    decimal(e, id, i64::from(value))
}

pub(super) fn append_long(e: &mut Engine, id: u64, value: i64) -> Result<u64, Error> {
    classes::initialize_engine(e, "java/lang/Long", e.current_tid)?;
    decimal(e, id, value)
}

fn decimal(e: &mut Engine, id: u64, value: i64) -> Result<u64, Error> {
    let mut b = buffer(e, id)?;
    classes::initialize_engine(e, "java/lang/Integer", e.current_tid)?;

    let width =
        value.unsigned_abs().checked_ilog10().unwrap_or(0) as usize + 1 + usize::from(value < 0);
    let end = ensure_capacity(e, &mut b, width)?;
    if b.wide {
        classes::initialize_engine(e, UTF, e.current_tid)?;
    }
    let mut digits = [0_u16; 20];
    let mut start = digits.len();
    let mut remaining = if value > 0 { -value } else { value };
    let digit = |name: &str, index: usize| -> Result<u16, Error> {
        let fields = &e.java_methods.classes["java/lang/Integer"].fields;
        let Some(Value::Reference(array)) = fields.get(&(name.into(), "[B".into())) else {
            return Err(invalid("missing Integer digit table"));
        };
        arrays::primitive_bytes(e, *array)?
            .get(index)
            .copied()
            .map(u16::from)
            .ok_or_else(|| invalid("short Integer digit table"))
    };
    while remaining <= -100 {
        let quotient = remaining / 100;
        let pair = (quotient * 100 - remaining) as usize;
        start -= 2;
        digits[start + 1] = digit("DigitOnes", pair)?;
        digits[start] = digit("DigitTens", pair)?;
        remaining = quotient;
    }
    let pair = (-remaining) as usize;
    start -= 1;
    digits[start] = if b.wide {
        48 + (pair % 10) as u16
    } else {
        digit("DigitOnes", pair)?
    };
    if pair >= 10 {
        start -= 1;
        digits[start] = if b.wide {
            48 + (pair / 10) as u16
        } else {
            digit("DigitTens", pair)?
        };
    }
    if value < 0 {
        start -= 1;
        digits[start] = 45;
    }
    debug_assert_eq!(digits.len() - start, width);
    write_units(e, id, &b, &digits[start..], b.count, end)
}

fn ensure_capacity(e: &mut Engine, b: &mut Buffer, width: usize) -> Result<usize, Error> {
    let end = b
        .count
        .checked_add(width)
        .filter(|&n| n <= strings::MAX_UNITS)
        .ok_or_else(|| invalid("builder string resource limit"))?;
    if end > b.capacity {
        classes::initialize_engine(e, "java/util/Arrays", e.current_tid)?;
        let capacity = end.max(b.capacity * 2 + 2);
        resize(e, b, capacity, false)?;
    }
    Ok(end)
}

fn write_units(
    e: &mut Engine,
    id: u64,
    b: &Buffer,
    text: &[u16],
    start: usize,
    count: usize,
) -> Result<u64, Error> {
    let data = arrays::byte_slice_mut(e, b.array)?;
    let end = start + text.len();
    if b.wide {
        for (pair, u) in data[start * 2..end * 2].chunks_exact_mut(2).zip(text) {
            pair.copy_from_slice(&u.to_le_bytes());
        }
    } else {
        for (byte, &unit) in data[start..end].iter_mut().zip(text) {
            *byte = unit as u8;
        }
    }
    let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
    fields.insert(key("value", "[B"), Value::Reference(b.array));
    fields.insert(key("coder", "B"), Value::Byte(i8::from(b.wide)));
    fields.insert(key("count", "I"), Value::Int(count as i32));
    Ok(id)
}

pub(super) fn to_string(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let b = buffer(e, id)?;
    if b.count == 0 {
        return strings::intern_units(e, &[]);
    }
    classes::initialize_engine(e, if b.wide { UTF } else { LATIN }, e.current_tid)?;
    classes::initialize_engine(e, "java/lang/StringFactory", e.current_tid)?;
    copy_string(e, id)
}
pub(super) fn copy_string(e: &mut Engine, id: u64) -> Result<u64, Error> {
    strings::create(e, &units(e, id, OWNER)?)
}

pub(super) fn units(e: &Engine, id: u64, owner: &str) -> Result<Vec<u16>, Error> {
    let b = storage(e, id, owner)?;
    let bytes = arrays::primitive_bytes(e, b.array)?;
    string_factories::coded(&bytes[..b.count << usize::from(b.wide)], i8::from(b.wide))
}

fn set_cache(e: &mut Engine, id: u64, value: u64) -> Result<(), Error> {
    super::constructors::assign(
        e,
        id,
        BUFFER,
        "toStringCache",
        "Ljava/lang/String;",
        Value::Reference(value),
    )
}

// Android 16 StringBuffer.java:720–726 caches only the first snapshot.
pub(super) fn buffer_text(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let b = storage(e, id, BUFFER)?;
    let slot = (
        BUFFER.into(),
        "toStringCache".into(),
        "Ljava/lang/String;".into(),
    );
    let Some(&Value::Reference(cache)) = e.java_instances.values[&id].fields.get(&slot) else {
        return Err(invalid("missing StringBuffer text cache"));
    };
    if cache != 0 {
        return strings::create(e, &strings::contents(e, cache)?);
    }
    classes::initialize_engine(e, if b.wide { UTF } else { LATIN }, e.current_tid)?;
    let value = if b.count == 0 {
        strings::intern_units(e, &[])?
    } else {
        strings::create(e, &units(e, id, BUFFER)?)?
    };
    set_cache(e, id, value)?;
    Ok(value)
}

pub(super) fn buffer_length(e: &Engine, id: u64) -> Result<usize, Error> {
    Ok(storage(e, id, BUFFER)?.count)
}
