//! Android 16 `MessageDigest` with engine-local SHA-2 contexts supplied by ring.
use crate::{
    java::{
        arrays,
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct, throwable},
        instances::Construction,
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;
use ring::digest::{Context, SHA256, SHA384, SHA512};

const OWNER: &str = "java/security/MessageDigest";
const DELEGATE: &str = "java/security/MessageDigest$Delegate";
const FACTORY: &str = "(Ljava/lang/String;)Ljava/security/MessageDigest;";
const API: &[(&str, &str, u32)] = &[
    ("getInstance", FACTORY, 9),
    ("getAlgorithm", "()Ljava/lang/String;", 17),
    ("getDigestLength", "()I", 17),
    ("reset", "()V", 1),
    ("update", "(B)V", 1),
    ("update", "([B)V", 1),
    ("update", "([BII)V", 1),
    ("digest", "()[B", 1),
    ("digest", "([B)[B", 1),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { API } else { &[] })
        .iter()
        .map(|&(name, desc, flags)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags: flags,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid MessageDigest invocation".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if owner != OWNER {
        return Ok(false);
    }
    let Some(&(_, _, flags)) = API
        .iter()
        .find(|&&(n, d, f)| n == name && d == desc && (f & 8 != 0) == is_static)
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

fn create(e: &mut Engine, name: u64) -> Result<u64, Error> {
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let text = String::from_utf16(&crate::strings::contents(e, name)?).map_err(|_| invalid())?;
    let algorithm = match text.to_ascii_uppercase().as_str() {
        "SHA-256" | "SHA256" => &SHA256,
        "SHA-384" | "SHA384" => &SHA384,
        "SHA-512" | "SHA512" => &SHA512,
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unsupported MessageDigest algorithm {text}"
            )))
        }
    };
    let id = construct(
        e,
        &["java/security/MessageDigestSpi", OWNER, DELEGATE],
        |e, id, owner| {
            if owner == OWNER {
                assign(
                    e,
                    id,
                    owner,
                    "algorithm",
                    "Ljava/lang/String;",
                    Value::Reference(name),
                )?;
            }
            Ok(())
        },
    )?;
    e.security
        .java_digests
        .insert(id, (Context::new(algorithm), name));
    Ok(id)
}

fn feed(
    e: &mut Engine,
    ctx: &mut Context,
    array: u64,
    range: Option<(u32, u32)>,
) -> Result<(), Error> {
    if array == 0 {
        let object = if range.is_some() {
            throwable::argument_without_message(e)?
        } else {
            throwable::throw_null(e)?
        };
        return Err(Error::UncaughtJavaException { object });
    }
    if arrays::descriptor(e, array) != Some("[B") {
        return Err(invalid());
    }
    let bytes = arrays::primitive_bytes(e, array)?;
    let data = if let Some((offset, len)) = range {
        let Some(data) = bytes
            .get(offset as usize..)
            .and_then(|s| s.get(..len as usize))
        else {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_without_message(e)?,
            });
        };
        data
    } else {
        bytes
    };
    ctx.update(data);
    Ok(())
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    if let (None, "getInstance", FACTORY, [Reference(algorithm)]) = (receiver, name, desc, args) {
        return create(e, *algorithm).map(Returned::Reference);
    }
    let id = receiver.ok_or_else(invalid)?;
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == DELEGATE && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let (mut ctx, label) = e
        .security
        .java_digests
        .get(&id)
        .ok_or_else(invalid)?
        .clone();
    let algorithm = ctx.algorithm();
    match (name, desc, args) {
        ("getDigestLength", "()I", []) => return Ok(Returned::Word(algorithm.output_len() as u32)),
        ("getAlgorithm", "()Ljava/lang/String;", []) => return Ok(Returned::Reference(label)),
        ("reset", "()V", []) => ctx = Context::new(algorithm),
        ("update", "(B)V", [Word(byte)]) => ctx.update(&[*byte as u8]),
        ("update", "([B)V", [Reference(array)]) | ("digest", "([B)[B", [Reference(array)]) => {
            feed(e, &mut ctx, *array, None)?;
        }
        ("update", "([BII)V", [Reference(array), Word(start), Word(len)]) => {
            feed(e, &mut ctx, *array, Some((*start, *len)))?;
        }
        ("digest", "()[B", []) => {}

        _ => return Err(invalid()),
    }
    let result = if name == "digest" {
        let bytes = e.new_byte_array(ctx.finish().as_ref())?;
        ctx = Context::new(algorithm);
        Returned::Reference(bytes)
    } else {
        Returned::Void
    };
    e.security.java_digests.insert(id, (ctx, label));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Register::{Reference, Word};

    fn instance(e: &mut Engine, label: &str) -> u64 {
        let name = e.new_string(label).unwrap();
        let Returned::Reference(id) =
            invoke(e, None, "getInstance", FACTORY, &[Reference(name)]).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            invoke(e, Some(id), "getAlgorithm", "()Ljava/lang/String;", &[]).unwrap(),
            Returned::Reference(name)
        );
        id
    }
    fn finish(e: &mut Engine, id: u64, input: Option<u64>) -> String {
        use std::fmt::Write;
        let result = match input {
            Some(array) => invoke(e, Some(id), "digest", "([B)[B", &[Reference(array)]),
            None => invoke(e, Some(id), "digest", "()[B", &[]),
        };
        let Returned::Reference(array) = result.unwrap() else {
            panic!()
        };
        let mut text = String::new();
        for byte in arrays::primitive_bytes(e, array).unwrap() {
            write!(text, "{byte:02x}").unwrap();
        }
        text
    }
    // JDK MessageDigest.update((byte)'a'), update({0,'b','c'},1,2), digest(), digest().
    #[test]
    fn streaming_and_one_shot_match_jdk_and_reset_after_finish() {
        let mut e = Engine::new().unwrap();
        let all = e.new_byte_array(b"abc").unwrap();
        let tail = e.new_byte_array(b"\0bc").unwrap();
        let vectors = [
            (
                "SHA-256",
                concat!(
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9c",
                    "b410ff61f20015ad"
                ),
                concat!(
                    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934c",
                    "a495991b7852b855"
                ),
            ),
            (
                "SHA-384",
                concat!(
                    "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded163",
                    "1a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
                ),
                concat!(
                    "38b060a751ac96384cd9327eb1b1e36a21fdb71114be0743",
                    "4c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b"
                ),
            ),
            (
                "SHA-512",
                concat!(
                    "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea2",
                    "0a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd",
                    "454d4423643ce80e2a9ac94fa54ca49f"
                ),
                concat!(
                    "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc",
                    "83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f",
                    "63b931bd47417a81a538327af927da3e"
                ),
            ),
        ];
        for (label, abc, empty) in vectors {
            let id = instance(&mut e, label);
            assert_eq!(
                invoke(&mut e, Some(id), "getDigestLength", "()I", &[]).unwrap(),
                Returned::Word((abc.len() / 2) as u32)
            );
            invoke(&mut e, Some(id), "update", "(B)V", &[Word(97)]).unwrap();
            let second = instance(&mut e, label);
            assert_eq!(finish(&mut e, second, Some(all)), abc);
            assert!(matches!(
                invoke(
                    &mut e,
                    Some(id),
                    "update",
                    "([BII)V",
                    &[Reference(tail), Word(1), Word(3)]
                ),
                Err(Error::UncaughtJavaException { .. })
            ));
            invoke(
                &mut e,
                Some(id),
                "update",
                "([BII)V",
                &[Reference(tail), Word(1), Word(2)],
            )
            .unwrap();
            assert_eq!(finish(&mut e, id, None), abc);
            assert_eq!(finish(&mut e, id, None), empty);
            invoke(&mut e, Some(id), "update", "([B)V", &[Reference(all)]).unwrap();
            invoke(&mut e, Some(id), "reset", "()V", &[]).unwrap();
            assert_eq!(finish(&mut e, id, None), empty);
        }
    }

    #[test]
    fn unknown_algorithm_does_not_publish_a_digest() {
        let mut e = Engine::new().unwrap();
        let name = e.new_string("not-supported").unwrap();
        assert!(matches!(
            create(&mut e, name),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(e.security.java_digests.is_empty());
    }

    fn call(e: &mut Engine, slot: u32, args: &[u64]) -> u64 {
        let env = crate::jni::install_env(e).unwrap().0;
        e.set_ret(env).unwrap();
        for (i, &arg) in args.iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32 + 1), arg).unwrap();
        }
        crate::jni::guest_call(e, slot).unwrap();
        assert_eq!(crate::jni::pending(e), None);
        e.reg(0).unwrap()
    }

    #[test]
    fn jni_factory_and_virtual_digest_return_real_bytes() {
        let mut e = Engine::new().unwrap();
        crate::jni::install_jvm(&mut e).unwrap();
        let mirror = e.intern_class(OWNER).unwrap();
        let class = call(&mut e, 21, &[mirror]);
        let [get, factory, digest, desc] = ["getInstance", FACTORY, "digest", "([B)[B"].map(|s| {
            let address = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
            e.write(address, format!("{s}\0").as_bytes()).unwrap();
            address
        });
        let make = call(&mut e, 113, &[class, get, factory]);
        let hash = call(&mut e, 33, &[class, digest, desc]);
        let label = e.new_string("SHA-256").unwrap();
        let id = call(&mut e, 114, &[class, make, label]);
        let input = e.new_byte_array(b"abc").unwrap();
        let bytes = call(&mut e, 34, &[id, hash, input]);
        let bytes = crate::jni::resolve_reference(&e, bytes).unwrap();
        assert_eq!(
            arrays::primitive_bytes(&e, bytes).unwrap(),
            ring::digest::digest(&SHA256, b"abc").as_ref()
        );
    }
}
