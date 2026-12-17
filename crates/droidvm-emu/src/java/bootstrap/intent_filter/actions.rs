//! Android 16 IntentFilter.java:814–823,850–892. Actions are interned
//! on insertion. Queries compare String contents without interning.
use super::{
    storage::{invalid, Storage},
    Engine, Error, Value, OWNER, SET,
};
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    constructors::throwable,
    instances::Construction,
};
use crate::strings;
use droidvm_apk::dex::Method;

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("addAction", "(Ljava/lang/String;)V"),
        ("countActions", "()I"),
        ("hasAction", "(Ljava/lang/String;)Z"),
        ("matchAction", "(Ljava/lang/String;)Z"),
    ]
    .into_iter()
    .filter(move |_| class == OWNER)
    .map(|(name, desc)| Method {
        name: name.into(),
        descriptor: desc.into(),
        access_flags: 17,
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
                m.name == name && m.descriptor == desc && m.access_flags == 17 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unverified IntentFilter declaration".into(),
        ));
    }
    Ok(true)
}

fn actions(e: &Engine, id: u64) -> Result<(u64, Storage, i32), Error> {
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            o.construction == Construction::Complete && o.constructed_owners.contains(OWNER)
        })
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(set)) =
        obj.fields
            .get(&(OWNER.into(), "mActions".into(), SET.into()))
    else {
        return Err(invalid());
    };
    let obj = e
        .java_instances
        .values
        .get(&set)
        .filter(|o| o.construction == Construction::Complete && o.class == "android/util/ArraySet")
        .ok_or_else(invalid)?;
    let field = |name: &str, ty: &str| obj.fields.get(&(obj.class.clone(), name.into(), ty.into()));
    let (
        Some(&Value::Reference(hashes)),
        Some(&Value::Reference(values)),
        Some(&Value::Int(size)),
        Some(Value::Boolean(false)),
    ) = (
        field("mHashes", "[I"),
        field("mArray", "[Ljava/lang/Object;"),
        field("mSize", "I"),
        field("mIdentityHashCode", "Z"),
    )
    else {
        return Err(invalid());
    };
    let storage = Storage { hashes, values };
    if size < 0 || size > storage.capacity(e)? {
        return Err(invalid());
    }
    Ok((set, storage, size))
}

fn locate(
    e: &Engine,
    storage: Storage,
    size: i32,
    hash: i32,
    action: u64,
) -> Result<(bool, i32), Error> {
    let mut low = 0;
    let mut high = size;
    while low < high {
        let mid = low + (high - low) / 2;
        if storage.hash(e, mid)? < hash {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    let key = strings::contents(e, action)?;
    while low < size && storage.hash(e, low)? == hash {
        let current = arrays::get_reference(e, storage.values, low)?;
        if action == current || strings::contents(e, current)? == key {
            return Ok((true, low));
        }
        low += 1;
    }
    Ok((false, low))
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let (set, storage, size) = actions(e, id)?;
    let action = match (name, args) {
        ("countActions", []) => return Ok(Returned::Word(size as u32)),
        ("addAction" | "hasAction" | "matchAction", [Register::Reference(id)]) => *id,
        ("addAction" | "hasAction" | "matchAction", [Register::Word(0)]) => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid IntentFilter arguments".into(),
            ))
        }
    };
    if action == 0 {
        if name != "addAction" {
            return Ok(Returned::Word(0));
        }
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let action = if name == "addAction" {
        strings::intern_object(e, action)?
    } else {
        action
    };
    let hash = strings::hash_code(e, action)? as i32;
    let (found, index) = locate(e, storage, size, hash, action)?;
    if name != "addAction" {
        return Ok(Returned::Word(u32::from(found)));
    }
    if !found {
        storage.insert(e, set, size, index, hash, action)?;
    }
    Ok(Returned::Void)
}
