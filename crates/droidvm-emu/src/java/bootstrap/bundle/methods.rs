//! Android 16 BaseBundle.java:810–812, 1147–1173, 1306–1331, 1444–1469.
mod extras;
use super::{array_map, backing, keys, Value, BASE, OWNER};
use crate::java::{
    bootstrap::log,
    bytecode::{Register, Returned},
    classes,
    constructors::throwable,
    linking::{self, Dispatch},
    types,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const GET: &str = "(Ljava/lang/String;)Ljava/lang/String;";
const DEFAULT: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
const INT: &str = "(Ljava/lang/String;)I";
const INT_DEFAULT: &str = "(Ljava/lang/String;I)I";
const KEY_SET: &str = "()Ljava/util/Set;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let entries: &[(&str, &str)] = match owner {
        BASE => &[
            ("getString", GET),
            ("getString", DEFAULT),
            ("getInt", INT),
            ("getInt", INT_DEFAULT),
            ("keySet", KEY_SET),
        ],
        keys::KEYS => &[("iterator", "()Ljava/util/Iterator;")],
        keys::ITER => &[("hasNext", "()Z"), ("next", "()Ljava/lang/Object;")],
        _ => &[],
    };
    entries
        .iter()
        .chain(extras::methods(owner))
        .map(|(name, ty)| Method {
            name: (*name).into(),
            descriptor: (*ty).into(),
            access_flags: 1,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid bundle method or arguments".into())
}

fn string(e: &Engine, arg: Register) -> Result<u64, Error> {
    match arg {
        Register::Word(0) | Register::Reference(0) => Ok(0),
        Register::Reference(id) if strings::is_string(e, id) => Ok(id),
        _ => Err(invalid()),
    }
}

fn type_warning(
    e: &mut Engine,
    key: u64,
    value: u64,
    expected: &str,
    default: &str,
) -> Result<(), Error> {
    let name = if let Some(array) = crate::java::arrays::descriptor(e, value) {
        array.replace('/', ".")
    } else if strings::is_string(e, value) {
        "java.lang.String".to_owned()
    } else {
        e.java_instances
            .values
            .get(&value)
            .ok_or_else(invalid)?
            .class
            .replace('/', ".")
    };
    let exception = throwable::construct_native(
        e,
        "java/lang/ClassCastException",
        throwable::Message::Text(&format!("{name} cannot be cast to java.lang.{expected}")),
    )?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    let tag = e.intern_utf16_string(&"Bundle".encode_utf16().collect::<Vec<_>>())?;
    let mut msg: Vec<_> = "Key ".encode_utf16().collect();
    if key == 0 {
        msg.extend("null".encode_utf16());
    } else {
        msg.extend_from_slice(&strings::contents(e, key)?);
    }
    msg.extend(
        format!(" expected {expected} but value was a {name}.  The default value {default} was returned.")
            .encode_utf16(),
    );
    let text = strings::create(e, &msg)?;
    log::invoke(e, "w", tag, text, None)?;
    let text = e.new_string("Attempt to cast generated internal exception:")?;
    log::invoke(e, "w", tag, text, Some(exception))?;
    Ok(())
}

fn materialized_map(e: &Engine, id: u64) -> Result<u64, Error> {
    if e.java_instances
        .values
        .get(&id)
        .is_none_or(|v| v.class != OWNER)
    {
        return Err(invalid());
    }
    if keys::field(e, id, BASE, "mParcelledData", "Landroid/os/Parcel;")? != Value::Reference(0)
        || keys::field(e, id, BASE, "mLazyValues", "I")? != Value::Int(0)
    {
        return Err(Error::JavaLinkingUnavailable(
            "parcelled or lazy Bundle values".into(),
        ));
    }
    backing(e, id)
}

// Bundle(Bundle) preserves references but gives the copy its own map.
pub(in crate::java) fn copy_bundle(e: &mut Engine, bundle: u64) -> Result<u64, Error> {
    let src = materialized_map(e, bundle)?;
    let copy = e.new_empty_bundle()?;
    let dest = materialized_map(e, copy)?;
    array_map::copy_into_fresh(e, dest, src)?;
    for (name, ty) in [("mClassLoader", "Ljava/lang/ClassLoader;"), ("mFlags", "I")] {
        let value = keys::field(e, bundle, BASE, name, ty)?;
        super::assign(e, copy, BASE, name, ty, value)?;
    }
    Ok(copy)
}

pub(in crate::java) fn get_int(
    e: &mut Engine,
    id: u64,
    key: u64,
    default: i32,
) -> Result<i32, Error> {
    let map = materialized_map(e, id)?;
    let value = array_map::lookup_string(e, map, key)?;
    if value == 0 {
        return Ok(default);
    }
    if e.java_instances
        .values
        .get(&value)
        .is_some_and(|v| v.class == "java/lang/Integer")
    {
        return Ok(crate::java::boxed::unbox_primitive(e, value, b'I')? as i32);
    }
    type_warning(e, key, value, "Integer", &default.to_string())?;
    Ok(default)
}

fn query(e: &mut Engine, id: u64, descriptor: &str, args: &[Register]) -> Result<u64, Error> {
    let map = materialized_map(e, id)?;
    let (key, default) = match (descriptor, args) {
        (KEY_SET, []) => return keys::view(e, map),
        (GET, [key]) => (string(e, *key)?, 0),
        (DEFAULT, [key, otherwise]) => (string(e, *key)?, string(e, *otherwise)?),
        _ => return Err(invalid()),
    };
    let value = array_map::lookup_string(e, map, key)?;
    if value != 0 {
        if strings::is_string(e, value) {
            return Ok(value);
        }
        type_warning(e, key, value, "String", "<null>")?;
    }
    Ok(default)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    opcode: u8,
) -> Result<Option<Returned>, Error> {
    let (implementation, dispatch) = match target.owner.as_str() {
        "Landroid/content/Intent;" => (extras::INTENT, Dispatch::Virtual),
        "Landroid/os/Bundle;"
            if extras::methods(OWNER)
                .iter()
                .any(|(n, d)| *n == target.name && *d == target.descriptor) =>
        {
            (OWNER, Dispatch::Virtual)
        }
        "Landroid/os/BaseBundle;" | "Landroid/os/Bundle;" => (BASE, Dispatch::Virtual),
        "Ljava/util/Set;" => (keys::KEYS, Dispatch::Interface),
        "Ljava/util/Iterator;" => (keys::ITER, Dispatch::Interface),
        _ => return Ok(None),
    };
    if !definitions(implementation)
        .any(|m| m.name == target.name && m.descriptor == target.descriptor)
    {
        return Ok(None);
    }
    if matches!(implementation, keys::KEYS | keys::ITER)
        && e.java_instances
            .values
            .get(&id)
            .is_none_or(|v| v.class != implementation)
    {
        return Ok(None);
    }
    if !matches!(
        (dispatch, opcode),
        (Dispatch::Virtual, 0x6e | 0x74) | (Dispatch::Interface, 0x72 | 0x78)
    ) {
        return Err(invalid());
    }
    if id == 0 {
        let method = types::pretty_method(target)?;
        let msg = format!("Attempt to invoke virtual method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &msg)?,
        });
    }
    let (class, slot) = linking::virtual_method(e, caller, target, id, dispatch)?;
    if class != implementation {
        return Ok(None);
    }
    let runtime = &e.java_methods.classes[&class];
    let method = &runtime.definition.methods[slot];
    if runtime.source.is_some()
        || runtime.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    if extras::methods(implementation)
        .iter()
        .any(|(n, d)| *n == target.name && *d == target.descriptor)
    {
        return extras::invoke(e, id, target, args, implementation == extras::INTENT).map(Some);
    }
    let result = match (implementation, target.name.as_str(), args) {
        (BASE, "getInt", [key]) => {
            Returned::Word(super::get_int(e, id, string(e, *key)?, 0)? as u32)
        }
        (BASE, "getInt", [key, Register::Word(default)]) => {
            Returned::Word(super::get_int(e, id, string(e, *key)?, *default as i32)? as u32)
        }
        (BASE, _, _) => Returned::Reference(query(e, id, &target.descriptor, args)?),
        (keys::KEYS, "iterator", []) => Returned::Reference(keys::iterator(e, id)?),
        (keys::ITER, "hasNext", []) => Returned::Word(u32::from(keys::cursor(e, id)?.is_some())),
        (keys::ITER, "next", []) => Returned::Reference(keys::next(e, id)?),
        _ => return Err(invalid()),
    };
    Ok(Some(result))
}
