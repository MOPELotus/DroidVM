//! Android 16 ArrayMap.java:925–974,1098–1100 and MapCollections.java:
//! 35–63,272–306,574–579. Cache the live key view, never the iterator.
use super::{array_map, assign, construct, Value, MAP};
use crate::java::{constructors::throwable, instances::Construction};
use crate::{Engine, Error};

const COLLECTIONS: &str = "android/util/MapCollections";
const BRIDGE: &str = "android/util/ArrayMap$1";
pub(super) const KEYS: &str = "android/util/MapCollections$KeySet";
pub(super) const ITER: &str = "android/util/MapCollections$ArrayIterator";
const COL: &str = "Landroid/util/MapCollections;";
const KEY_SET: &str = "Landroid/util/MapCollections$KeySet;";
const ARRAY_MAP: &str = "android/util/ArrayMap";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Bundle key view".into())
}

pub(super) fn field(
    e: &Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete && v.constructed_owners.contains(owner)
        })
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, owner, name, ty)? {
        Value::Reference(id) => Ok(id),
        _ => Err(invalid()),
    }
}

pub(super) fn view(e: &mut Engine, map: u64) -> Result<u64, Error> {
    let mut bridge = reference(e, map, ARRAY_MAP, "mCollections", COL)?;
    if bridge == 0 {
        bridge = construct(e, &[COLLECTIONS, BRIDGE], |e, id, owner| {
            if owner == BRIDGE {
                assign(e, id, BRIDGE, "this$0", MAP, Value::Reference(map))?;
            }
            Ok(())
        })?;
        assign(
            e,
            map,
            ARRAY_MAP,
            "mCollections",
            COL,
            Value::Reference(bridge),
        )?;
    }
    if reference(e, bridge, BRIDGE, "this$0", MAP)? != map {
        return Err(invalid());
    }
    let mut keys = reference(e, bridge, COLLECTIONS, "mKeySet", KEY_SET)?;
    if keys == 0 {
        keys = construct(e, &[KEYS], |e, id, owner| {
            assign(e, id, owner, "this$0", COL, Value::Reference(bridge))
        })?;
        assign(
            e,
            bridge,
            COLLECTIONS,
            "mKeySet",
            KEY_SET,
            Value::Reference(keys),
        )?;
    }
    if reference(e, keys, KEYS, "this$0", COL)? != bridge {
        return Err(invalid());
    }
    Ok(keys)
}

pub(super) fn iterator(e: &mut Engine, keys: u64) -> Result<u64, Error> {
    let bridge = reference(e, keys, KEYS, "this$0", COL)?;
    let map = reference(e, bridge, BRIDGE, "this$0", MAP)?;
    let size = array_map::size(e, map)?;
    construct(e, &[ITER], |e, id, owner| {
        assign(e, id, owner, "this$0", COL, Value::Reference(bridge))?;
        assign(e, id, owner, "mOffset", "I", Value::Int(0))?;
        assign(e, id, owner, "mSize", "I", Value::Int(size))
    })
}

pub(super) fn cursor(e: &Engine, id: u64) -> Result<Option<i32>, Error> {
    let (Value::Int(i), Value::Int(n), Value::Int(0)) = (
        field(e, id, ITER, "mIndex", "I")?,
        field(e, id, ITER, "mSize", "I")?,
        field(e, id, ITER, "mOffset", "I")?,
    ) else {
        return Err(invalid());
    };
    if !(0..=n).contains(&i) {
        return Err(invalid());
    }
    Ok((i < n).then_some(i))
}

pub(super) fn next(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let Some(i) = cursor(e, id)? else {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/util/NoSuchElementException", 0)?,
        });
    };
    let bridge = reference(e, id, ITER, "this$0", COL)?;
    let map = reference(e, bridge, BRIDGE, "this$0", MAP)?;
    let key = array_map::key_at(e, map, i)?;
    assign(e, id, ITER, "mIndex", "I", Value::Int(i + 1))?;
    assign(e, id, ITER, "mCanRemove", "Z", Value::Boolean(true))?;
    Ok(key)
}
