//! Android 16 Uri.java:639–640,1011–1070,1314–1316,2195–2232.
use super::{
    arrays, assign,
    codec::decode,
    components::{field, part},
    construct, reference, store, Engine, Error, Operand, Value, BASE, PATH, STRING,
};
use crate::strings;
pub(super) const LIST: &str = "android/net/Uri$PathSegments";
const TYPE: &str = "Landroid/net/Uri$PathSegments;";
const BUILDER: &str = "android/net/Uri$PathSegmentsBuilder";
const ARRAY: &str = "[Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let empty = list(e, 0, 0)?;
    store(e, LIST, "EMPTY", TYPE, Operand::Reference(empty))
}

fn list(e: &mut Engine, segments: u64, count: i32) -> Result<u64, Error> {
    construct(
        e,
        &[
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            LIST,
        ],
        |e, id, class| {
            if class == LIST {
                assign(e, id, LIST, "segments", ARRAY, Value::Reference(segments))?;
                assign(e, id, LIST, "size", "I", Value::Int(count))?;
            }
            Ok(())
        },
    )
}

fn size(e: &Engine, id: u64, owner: &str) -> Result<i32, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|o| o.fields.get(&(owner.into(), "size".into(), "I".into())))
    {
        Some(&Value::Int(v)) => Ok(v),
        _ => Err(Error::InvalidJavaField(format!("{owner}.size"))),
    }
}

fn add(e: &mut Engine, builder: u64, text: u64) -> Result<(), Error> {
    let mut data = field(e, builder, BUILDER, "segments", ARRAY)?;
    let count = size(e, builder, BUILDER)?;
    if data == 0 {
        data = arrays::allocate(e, BUILDER, ARRAY, 4)?;
    } else if count + 1 == arrays::length(e, data)? as i32 {
        data = arrays::copy_of::snapshot(e, data, (count + 1) * 2, true)?;
    }
    assign(
        e,
        builder,
        BUILDER,
        "segments",
        ARRAY,
        Value::Reference(data),
    )?;
    assign(e, builder, BUILDER, "size", "I", Value::Int(count + 1))?;
    arrays::put_reference(e, data, count, text)
}

fn build(e: &mut Engine, encoded: u64) -> Result<u64, Error> {
    if encoded == 0 {
        return reference(e, LIST, "EMPTY", TYPE);
    }
    let text = strings::contents(e, encoded)?;
    let builder = construct(e, &[BUILDER], |_, _, _| Ok(()))?;
    for raw in text.split(|u| *u == 47).filter(|raw| !raw.is_empty()) {
        let segment = decode(e, raw)?;
        add(e, builder, segment)?;
    }
    let data = field(e, builder, BUILDER, "segments", ARRAY)?;
    if data == 0 {
        return reference(e, LIST, "EMPTY", TYPE);
    }
    let result = list(e, data, size(e, builder, BUILDER)?)?;
    assign(e, builder, BUILDER, "segments", ARRAY, Value::Reference(0))?;
    Ok(result)
}

pub(in crate::java) fn path_segments(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let path = part(e, id, true)?;
    let cached = field(e, path, PATH, "pathSegments", TYPE)?;
    if cached != 0 {
        return Ok(cached);
    }
    let encoded = field(e, path, BASE, "encoded", STRING)?;
    let result = build(e, encoded)?;
    assign(
        e,
        path,
        PATH,
        "pathSegments",
        TYPE,
        Value::Reference(result),
    )?;
    Ok(result)
}

pub(in crate::java) fn segment_count(e: &Engine, id: u64) -> Result<i32, Error> {
    size(e, id, LIST)
}
pub(in crate::java) fn segment_at(e: &Engine, id: u64, index: i32) -> Result<u64, Error> {
    if !(0..segment_count(e, id)?).contains(&index) {
        return Err(Error::InvalidJavaObject(
            "Uri path segment outside list".into(),
        ));
    }
    arrays::get_reference(e, data(e, id)?, index)
}
pub(super) fn data(e: &Engine, id: u64) -> Result<u64, Error> {
    field(e, id, LIST, "segments", ARRAY)
}
