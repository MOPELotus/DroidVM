//! Android 16 `Signature.java`, lines 357, 603, 814 and 879–924. One verification provider.
//! Key material is supplied by the embedding application and scoped to its VM.
use crate::{
    java::{
        arrays,
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct},
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;
use ring::signature::{UnparsedPublicKey, ED25519};

const OWNER: &str = "java/security/Signature";
const DELEGATE: &str = "java/security/Signature$Delegate";
const KEY: &str = "sun/security/x509/X509Key";
const FACTORY: &str = "(Ljava/lang/String;)Ljava/security/Signature;";
const METHODS: &[(&str, &str, u32)] = &[
    ("getInstance", FACTORY, 9),
    ("getAlgorithm", "()Ljava/lang/String;", 17),
    ("initVerify", "(Ljava/security/PublicKey;)V", 17),
    ("update", "(B)V", 17),
    ("update", "([B)V", 17),
    ("update", "([BII)V", 17),
    ("verify", "([B)Z", 17),
    ("verify", "([BII)Z", 17),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { METHODS } else { &[] })
        .iter()
        .map(|&(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}

fn invalid(message: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("Signature: {message}"))
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let flags = if is_static { 9 } else { 17 };
    if owner != OWNER || !METHODS.contains(&(name, desc, flags)) {
        return Ok(false);
    }
    let c = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| invalid("missing class"))?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !c.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid("inconsistent class declaration"));
    }
    Ok(true)
}

impl Engine {
    /// Import the raw `Ed25519` public key for guest `Signature.initVerify`.
    /// The provider checks the encoding and signature at verification time.
    pub fn import_ed25519_public_key(&mut self, key: &[u8; 32]) -> Result<u64, Error> {
        let object = construct(self, &[KEY], |_, _, _| Ok(()))?;
        self.security.java_signature_keys.insert(object, *key);
        Ok(object)
    }
}

fn create(e: &mut Engine, algorithm: u64) -> Result<u64, Error> {
    let requested = String::from_utf16(&crate::strings::contents(e, algorithm)?)
        .map_err(|_| invalid("invalid algorithm name"))?;
    if !requested.eq_ignore_ascii_case("Ed25519") {
        return Err(invalid("unsupported algorithm"));
    }
    let object = construct(
        e,
        &["java/security/SignatureSpi", OWNER, DELEGATE],
        |e, id, owner| {
            if owner == OWNER {
                assign(
                    e,
                    id,
                    OWNER,
                    "algorithm",
                    "Ljava/lang/String;",
                    Value::Reference(algorithm),
                )?;
            }
            Ok(())
        },
    )?;
    e.security
        .java_signatures
        .insert(object, (None, Vec::new()));
    Ok(object)
}

fn bytes(e: &Engine, args: &[Register]) -> Result<Vec<u8>, Error> {
    use Register::{Reference, Word};
    let [Reference(array), tail @ ..] = args else {
        return Err(invalid("missing byte array"));
    };
    if arrays::descriptor(e, *array) != Some("[B") {
        return Err(invalid("expected byte array"));
    }
    let src = arrays::primitive_bytes(e, *array)?;
    match tail {
        [] => Ok(src.to_vec()),
        [Word(start), Word(len)] => src
            .get(*start as usize..)
            .and_then(|s| s.get(..*len as usize))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| invalid("invalid array range")),
        _ => Err(invalid("invalid array arguments")),
    }
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    if let (None, "getInstance", FACTORY, [Reference(alg)]) = (receiver, name, desc, args) {
        return create(e, *alg).map(Returned::Reference);
    }
    let id = receiver
        .filter(|id| e.security.java_signatures.contains_key(id))
        .ok_or_else(|| invalid("unexpected receiver"))?;
    match (name, desc, args) {
        ("getAlgorithm", "()Ljava/lang/String;", []) => {
            let field = (
                OWNER.into(),
                "algorithm".into(),
                "Ljava/lang/String;".into(),
            );
            let Some(Value::Reference(value)) = e.java_instances.values[&id].fields.get(&field)
            else {
                return Err(invalid("missing algorithm"));
            };
            return Ok(Returned::Reference(*value));
        }
        ("initVerify", "(Ljava/security/PublicKey;)V", [Reference(key)]) => {
            let public = *e
                .security
                .java_signature_keys
                .get(key)
                .ok_or_else(|| invalid("expected imported Ed25519 key"))?;
            assign(e, id, OWNER, "state", "I", Value::Int(3))?;
            e.security
                .java_signatures
                .insert(id, (Some(public), Vec::new()));
            return Ok(Returned::Void);
        }
        _ => {}
    }
    let public = e.security.java_signatures[&id]
        .0
        .ok_or_else(|| invalid("initVerify required"))?;
    let chunk = match (name, desc, args) {
        ("update", "(B)V", [Word(value)]) => vec![*value as u8],
        ("update", "([B)V" | "([BII)V", _) | ("verify", "([B)Z" | "([BII)Z", _) => bytes(e, args)?,
        _ => return Err(invalid("unsupported operation")),
    };
    if name == "verify" {
        let (_, buffer) = e
            .security
            .java_signatures
            .get_mut(&id)
            .ok_or_else(|| invalid("missing verification state"))?;
        let message = std::mem::take(buffer);
        let ok = UnparsedPublicKey::new(&ED25519, public)
            .verify(&message, &chunk)
            .is_ok();
        return Ok(Returned::Word(u32::from(ok)));
    }
    // Bound retained message data across all delegates, including repeated updates.
    let total: usize = e
        .security
        .java_signatures
        .values()
        .map(|(_, buf)| buf.len())
        .sum();
    if total + chunk.len() > 64 * 1024 * 1024 {
        return Err(Error::Allocation(
            "Signature message budget exceeded".into(),
        ));
    }
    e.security
        .java_signatures
        .get_mut(&id)
        .ok_or_else(|| invalid("missing verification state"))?
        .1
        .extend_from_slice(&chunk);
    Ok(Returned::Void)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Register::{Reference, Word};
    fn decode<const N: usize>(s: &str) -> [u8; N] {
        assert_eq!(s.len(), N * 2);
        std::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
    }
    #[test]
    fn verifies_jdk_ed25519_and_resets_after_verification() {
        // JDK 21 Signature.sign over UTF-8 "DroidVM", raw public-key bytes.
        let key = decode::<32>("54a1424ecb5249e385129a054a197ad3b8c21bdbdf9820eb5939094c2d88d4a8");
        let signature = decode::<64>(concat!(
            "0e822c62a707c94c79bce2fa61a03f1e9335396215c4c161949718612d1d898f",
            "562f622b8ba0fa6ef890f65ed5ebb91f09bd6d26ed4b6a5ca8ec3cdae2d9fa08"
        ));
        let mut e = Engine::new().unwrap();
        let public = e.import_ed25519_public_key(&key).unwrap();
        let algorithm = e.new_string("Ed25519").unwrap();
        let Returned::Reference(id) = invoke(
            &mut e,
            None,
            "getInstance",
            FACTORY,
            &[Reference(algorithm)],
        )
        .unwrap() else {
            panic!()
        };
        let data = e.new_byte_array(b"-roidVM-").unwrap();
        let signed = e.new_byte_array(&signature).unwrap();
        let verify = |e: &mut Engine| invoke(e, Some(id), "verify", "([B)Z", &[Reference(signed)]);
        assert!(verify(&mut e).is_err());
        invoke(
            &mut e,
            Some(id),
            "initVerify",
            "(Ljava/security/PublicKey;)V",
            &[Reference(public)],
        )
        .unwrap();
        for _ in 0..2 {
            invoke(&mut e, Some(id), "update", "(B)V", &[Word(u32::from(b'D'))]).unwrap();
            invoke(
                &mut e,
                Some(id),
                "update",
                "([BII)V",
                &[Reference(data), Word(1), Word(6)],
            )
            .unwrap();
            assert!(matches!(verify(&mut e), Ok(Returned::Word(1))));
            assert!(matches!(verify(&mut e), Ok(Returned::Word(0))));
        }
    }
}
