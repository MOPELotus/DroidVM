//! Android 16 libcore `SecretKeySpec` and `Mac`. The engine holds a ring HMAC
//! context for each initialized Mac, isolated from all other guest objects.
use crate::{
    java::{
        arrays,
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct_on, throwable},
        instances::Construction,
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;
use ring::hmac;

pub(in crate::java) const KEY_SPEC: &str = "javax/crypto/spec/SecretKeySpec";
const MAC: &str = "javax/crypto/Mac";
const STRING: &str = "Ljava/lang/String;";
const GET_ALGORITHM: &str = "()Ljava/lang/String;";

fn methods(owner: &str) -> &'static [(&'static str, &'static str, u32)] {
    match owner {
        KEY_SPEC => &[
            ("<init>", "([BLjava/lang/String;)V", 1),
            ("getAlgorithm", GET_ALGORITHM, 1),
            ("getFormat", GET_ALGORITHM, 1),
            ("getEncoded", "()[B", 1),
        ],
        MAC => &[
            ("getInstance", "(Ljava/lang/String;)Ljavax/crypto/Mac;", 25),
            ("getAlgorithm", GET_ALGORITHM, 17),
            ("getMacLength", "()I", 17),
            ("init", "(Ljava/security/Key;)V", 17),
            ("update", "(B)V", 17),
            ("update", "([B)V", 17),
            ("update", "([BII)V", 17),
            ("doFinal", "()[B", 17),
            ("doFinal", "([B)[B", 17),
            ("reset", "()V", 17),
        ],
        _ => &[],
    }
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    methods(owner)
        .iter()
        .map(|&(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Mac or SecretKeySpec call".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let Some(&(_, _, flags)) = methods(owner)
        .iter()
        .find(|&&(n, d, f)| name == n && desc == d && (f & 8 != 0) == is_static)
    else {
        return Ok(false);
    };
    let class = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}

fn bytes(e: &Engine, id: u64) -> Result<&[u8], Error> {
    if arrays::descriptor(e, id) != Some("[B") {
        return Err(invalid());
    }
    arrays::primitive_bytes(e, id)
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, descriptor: &str) -> Result<u64, Error> {
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    match instance
        .fields
        .get(&(owner.into(), name.into(), descriptor.into()))
    {
        Some(Value::Reference(v)) if *v != 0 => Ok(*v),
        _ => Err(invalid()),
    }
}

fn string(e: &Engine, id: u64) -> Result<String, Error> {
    String::from_utf16(&crate::strings::contents(e, id)?).map_err(|_| invalid())
}

pub(in crate::java) fn key_material(e: &Engine, id: u64) -> Result<(String, Vec<u8>), Error> {
    let algorithm = reference(e, id, KEY_SPEC, "algorithm", STRING)?;
    let key = reference(e, id, KEY_SPEC, "key", "[B")?;
    Ok((string(e, algorithm)?, bytes(e, key)?.to_vec()))
}

pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    let [Register::Reference(key), Register::Reference(algorithm)] = *args else {
        return Err(invalid());
    };
    construct_on(e, &[KEY_SPEC], receiver, |e, id, owner| {
        if key == 0 || algorithm == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, "Missing argument")?,
            });
        }
        crate::strings::contents(e, algorithm)?;
        let input = bytes(e, key)?;
        if input.is_empty() {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, "Empty key")?,
            });
        }
        let copy = input.to_vec();
        let key = e.new_byte_array(&copy)?;
        assign(e, id, owner, "key", "[B", Value::Reference(key))?;
        assign(
            e,
            id,
            owner,
            "algorithm",
            STRING,
            Value::Reference(algorithm),
        )
    })
}

fn create(e: &mut Engine, algorithm: u64) -> Result<Returned, Error> {
    if algorithm == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    if !string(e, algorithm)?.eq_ignore_ascii_case("HmacSHA256") {
        return Err(Error::JavaLinkingUnavailable(
            "only HmacSHA256 is available for Mac".into(),
        ));
    }
    construct_on(e, &[MAC], None, |e, id, owner| {
        assign(
            e,
            id,
            owner,
            "algorithm",
            STRING,
            Value::Reference(algorithm),
        )
    })
    .map(Returned::Reference)
}

fn update(e: &mut Engine, id: u64, args: &[Register]) -> Result<(), Error> {
    use Register::{Reference, Word};
    let data = match *args {
        [] | [Reference(0)] | [Reference(0), _, _] => return Ok(()),
        [Word(byte)] => vec![byte as u8],
        [Reference(array)] => bytes(e, array)?.to_vec(),
        [Reference(array), Word(offset), Word(length)] => {
            let range = offset.checked_add(length).and_then(|end| {
                (i32::try_from(end).is_ok()).then_some(offset as usize..end as usize)
            });
            let input = bytes(e, array)?;
            let Some(slice) = range.and_then(|r| input.get(r)) else {
                return Err(Error::UncaughtJavaException {
                    object: throwable::argument_with_message(e, "Bad arguments")?,
                });
            };
            slice.to_vec()
        }
        _ => return Err(invalid()),
    };
    e.security
        .mac_states
        .get_mut(&id)
        .ok_or_else(invalid)?
        .1
        .update(&data);
    Ok(())
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::Reference;
    let Some(id) = receiver else {
        return match (name, desc, args) {
            ("getInstance", "(Ljava/lang/String;)Ljavax/crypto/Mac;", [Reference(algorithm)]) => {
                create(e, *algorithm)
            }
            _ => Err(invalid()),
        };
    };
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let owner = obj.class.as_str();
    if !declared(e, owner, name, desc, false)? {
        return Err(invalid());
    }
    match (name, args) {
        ("getAlgorithm", []) => {
            return reference(e, id, owner, "algorithm", STRING).map(Returned::Reference)
        }
        ("getFormat", []) => {
            return e
                .intern_utf16_string(&"RAW".encode_utf16().collect::<Vec<_>>())
                .map(Returned::Reference)
        }
        ("getEncoded", []) => {
            let key = reference(e, id, KEY_SPEC, "key", "[B")?;
            let copy = bytes(e, key)?.to_vec();
            return e.new_byte_array(&copy).map(Returned::Reference);
        }
        ("getMacLength", []) => return Ok(Returned::Word(32)),
        ("init", [Reference(key)]) => {
            let (_, bytes) = key_material(e, *key)?;
            let key = hmac::Key::new(hmac::HMAC_SHA256, &bytes);
            let context = hmac::Context::with_key(&key);
            assign(e, id, MAC, "initialized", "Z", Value::Boolean(true))?;
            e.security.mac_states.insert(id, (key, context));
            return Ok(Returned::Void);
        }
        ("reset", []) => {
            if let Some((key, context)) = e.security.mac_states.get_mut(&id) {
                *context = hmac::Context::with_key(key);
            }
            return Ok(Returned::Void);
        }
        ("update" | "doFinal", _) => {}
        _ => return Err(invalid()),
    }
    if !e.security.mac_states.contains_key(&id) {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                e,
                throwable::ILLEGAL_STATE,
                throwable::Message::Text("MAC not initialized"),
            )?,
        });
    }
    update(e, id, args)?;
    if name == "update" {
        return Ok(Returned::Void);
    }
    let (key, context) = e.security.mac_states.get_mut(&id).ok_or_else(invalid)?;
    let tag = std::mem::replace(context, hmac::Context::with_key(key)).sign();
    e.new_byte_array(tag.as_ref()).map(Returned::Reference)
}

#[cfg(test)]
mod tests;
