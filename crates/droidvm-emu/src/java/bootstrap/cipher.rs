//! Android 16 libcore `Cipher` and `GCMParameterSpec`. The guest supplies both
//! the key and nonce. Only the ring-backed one-shot AES-GCM subset is exposed.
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
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM, AES_256_GCM};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const CIPHER: &str = "javax/crypto/Cipher";
pub(in crate::java) const SPEC: &str = "javax/crypto/spec/GCMParameterSpec";
const STRING: &str = "Ljava/lang/String;";
const METHODS: &[(&str, &str, u32)] = &[
    (
        "getInstance",
        "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
        25,
    ),
    ("getAlgorithm", "()Ljava/lang/String;", 17),
    (
        "init",
        "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
        17,
    ),
    ("getIV", "()[B", 17),
    ("updateAAD", "([B)V", 17),
    ("doFinal", "()[B", 17),
    ("doFinal", "([B)[B", 17),
];
const PARAMS: &[(&str, &str, u32)] = &[
    ("<init>", "(I[B)V", 1),
    ("<init>", "(I[BII)V", 1),
    ("getTLen", "()I", 1),
    ("getIV", "()[B", 1),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    match owner {
        CIPHER => METHODS,
        SPEC => PARAMS,
        _ => &[],
    }
    .iter()
    .map(|&(name, descriptor, access_flags)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid cipher invocation or parameters".into())
}
fn unavailable(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("AES-GCM: {reason}"))
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if owner != CIPHER && owner != SPEC {
        return Ok(false);
    }
    let Some(m) = definitions(owner)
        .find(|m| m.name == name && m.descriptor == desc && (m.access_flags & 8 != 0) == is_static)
    else {
        return Ok(false);
    };
    let class = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if class.bootstrap_shape.is_none()
        || class.source.is_some()
        || !class.definition.methods.iter().any(|d| {
            d.name == name
                && d.descriptor == desc
                && d.access_flags == m.access_flags
                && d.code.is_none()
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

pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    use Register::{Reference, Word};
    let (bits, id, start, len) = match *args {
        [Word(bits), Reference(id)] => (bits, id, 0, None),
        [Word(bits), Reference(id), Word(start), Word(len)] => (bits, id, start, Some(len)),
        _ => return Err(invalid()),
    };
    construct_on(e, &[SPEC], receiver, |e, object, _| {
        if bits > i32::MAX as u32 || id == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_without_message(e)?,
            });
        }
        let data = bytes(e, id)?;
        let start = start as usize;
        let Some(iv) = data
            .get(start..)
            .and_then(|tail| tail.get(..len.map_or(tail.len(), |n| n as usize)))
        else {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_without_message(e)?,
            });
        };
        let iv = iv.to_vec();
        let copy = e.new_byte_array(&iv)?;
        assign(e, object, SPEC, "tLen", "I", Value::Int(bits as i32))?;
        assign(e, object, SPEC, "iv", "[B", Value::Reference(copy))
    })
}

fn field<'a>(
    e: &'a Engine,
    id: u64,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<&'a Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), desc.into())))
        .ok_or_else(invalid)
}

fn parameters(e: &Engine, id: u64) -> Result<(u32, &[u8]), Error> {
    let Value::Int(bits) = field(e, id, SPEC, "tLen", "I")? else {
        return Err(invalid());
    };
    let Value::Reference(iv) = field(e, id, SPEC, "iv", "[B")? else {
        return Err(invalid());
    };
    Ok((*bits as u32, bytes(e, *iv)?))
}

#[derive(Default)]
pub(crate) struct State {
    sessions: HashMap<u64, Session>,
    used: HashSet<[u8; 32]>,
}
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CipherState")
            .field("sessions", &self.sessions.len())
            .finish_non_exhaustive()
    }
}

struct Session {
    key: LessSafeKey,
    encrypt: bool,
    iv: [u8; 12],
    aad: Vec<u8>,
    fingerprint: [u8; 32],
    finished: bool,
}
impl Session {
    fn new(encrypt: bool, key: &[u8], iv: [u8; 12]) -> Result<Self, Error> {
        let algorithm = match key.len() {
            16 => &AES_128_GCM,
            32 => &AES_256_GCM,
            _ => return Err(unavailable("expected a 128-bit or 256-bit key")),
        };
        let fingerprint = Sha256::new()
            .chain_update(key)
            .chain_update(iv)
            .finalize()
            .into();
        let key = UnboundKey::new(algorithm, key).map_err(|_| invalid())?;
        Ok(Self {
            key: LessSafeKey::new(key),
            encrypt,
            iv,
            aad: Vec::new(),
            fingerprint,
            finished: false,
        })
    }
}
impl State {
    fn finish(&mut self, id: u64, mut input: Vec<u8>) -> Result<Vec<u8>, Error> {
        let s = self
            .sessions
            .get_mut(&id)
            .filter(|s| !s.finished)
            .ok_or_else(invalid)?;
        let nonce = Nonce::assume_unique_for_key(s.iv);
        let aad = Aad::from(std::mem::take(&mut s.aad));
        if s.encrypt {
            s.finished = true;
            // Even separate guest Cipher objects must not seal twice under
            // the same key and nonce. Keep no raw key bytes in this ledger.
            if self.used.len() >= 65536 || !self.used.insert(s.fingerprint) {
                return Err(unavailable("nonce reused or nonce budget exceeded"));
            }
            s.key
                .seal_in_place_append_tag(nonce, aad, &mut input)
                .map_err(|_| unavailable("encryption failed"))?;
        } else {
            let plain = s
                .key
                .open_in_place(nonce, aad, &mut input)
                .map_err(|_| unavailable("authentication failed"))?;
            let len = plain.len();
            input.truncate(len);
        }
        Ok(input)
    }
}

fn init(e: &mut Engine, id: u64, mode: u32, key: u64, spec: u64) -> Result<Returned, Error> {
    e.security.ciphers.sessions.remove(&id);
    let (name, key) = super::mac::key_material(e, key)?;
    let (bits, iv) = parameters(e, spec)?;
    if !matches!(mode, 1 | 2) || !name.eq_ignore_ascii_case("AES") || bits != 128 {
        return Err(unavailable(
            "expected encryption or decryption, AES key and 128-bit tag",
        ));
    }
    let iv = iv
        .try_into()
        .map_err(|_| unavailable("expected a 96-bit IV"))?;
    let s = Session::new(mode == 1, &key, iv)?;
    if s.encrypt && e.security.ciphers.used.contains(&s.fingerprint) {
        return Err(unavailable("nonce reused"));
    }
    e.security.ciphers.sessions.insert(id, s);
    Ok(Returned::Void)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    let Some(id) = receiver else {
        let ("getInstance", [Reference(algorithm)]) = (name, args) else {
            return Err(invalid());
        };
        let text =
            String::from_utf16(&crate::strings::contents(e, *algorithm)?).map_err(|_| invalid())?;
        if !text.eq_ignore_ascii_case("AES/GCM/NoPadding") {
            return Err(unavailable("unsupported transformation"));
        }
        return construct_on(e, &[CIPHER], None, |e, id, _| {
            assign(
                e,
                id,
                CIPHER,
                "transformation",
                STRING,
                Value::Reference(*algorithm),
            )
        })
        .map(Returned::Reference);
    };
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == SPEC)
    {
        let (bits, iv) = parameters(e, id)?;
        return match (name, args) {
            ("getTLen", []) => Ok(Returned::Word(bits)),
            ("getIV", []) => {
                let copy = iv.to_vec();
                e.new_byte_array(&copy).map(Returned::Reference)
            }
            _ => Err(invalid()),
        };
    }
    let Value::Reference(transformation) = *field(e, id, CIPHER, "transformation", STRING)? else {
        return Err(invalid());
    };
    match (name, args) {
        ("getAlgorithm", []) => Ok(Returned::Reference(transformation)),
        ("init", [Word(mode), Reference(key), Reference(spec)]) => init(e, id, *mode, *key, *spec),
        ("getIV", []) => {
            let iv = e.security.ciphers.sessions.get(&id).ok_or_else(invalid)?.iv;
            e.new_byte_array(&iv).map(Returned::Reference)
        }
        ("updateAAD", [Reference(input)]) => {
            let data = bytes(e, *input)?.to_vec();
            let s = e
                .security
                .ciphers
                .sessions
                .get_mut(&id)
                .filter(|s| !s.finished)
                .ok_or_else(invalid)?;
            if s.aad.len() + data.len() > 16 * 1024 * 1024 {
                return Err(unavailable("AAD budget exceeded"));
            }
            s.aad.extend_from_slice(&data);
            Ok(Returned::Void)
        }
        ("doFinal", _) => {
            let data = match (desc, args) {
                ("()[B", []) => vec![],
                ("([B)[B", [Reference(input)]) => bytes(e, *input)?.to_vec(),
                _ => return Err(invalid()),
            };
            let out = e.security.ciphers.finish(id, data)?;
            e.new_byte_array(&out).map(Returned::Reference)
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_parameters_copy_the_selected_slice_and_do_not_expose_the_iv() {
        use Register::{Reference, Word};
        let mut e = Engine::new().unwrap();
        let source = e.new_byte_array(&[1, 2, 3, 4]).unwrap();
        let spec = constructor(
            &mut e,
            None,
            &[Word(128), Reference(source), Word(1), Word(2)],
        )
        .unwrap();
        arrays::byte_slice_mut(&mut e, source).unwrap()[1] = 77;
        let Returned::Reference(first) = invoke(&mut e, Some(spec), "getIV", "()[B", &[]).unwrap()
        else {
            panic!()
        };
        assert_eq!(bytes(&e, first).unwrap(), &[2, 3]);
        arrays::byte_slice_mut(&mut e, first).unwrap()[0] = 99;
        assert_eq!(parameters(&e, spec).unwrap(), (128, &[2, 3][..]));
    }

    #[test]
    fn guest_cipher_uses_key_spec_and_authenticated_data() {
        use Register::{Reference, Word};
        let mut e = Engine::new().unwrap();
        let raw = e.new_byte_array(&[0x12; 32]).unwrap();
        let aes = e.new_string("AES").unwrap();
        let key = super::super::mac::constructor(&mut e, None, &[Reference(raw), Reference(aes)])
            .unwrap();
        let nonce = e.new_byte_array(&[0x34; 12]).unwrap();
        let spec = constructor(&mut e, None, &[Word(128), Reference(nonce)]).unwrap();
        let algorithm = e.new_string("AES/GCM/NoPadding").unwrap();
        let Returned::Reference(id) = invoke(
            &mut e,
            None,
            "getInstance",
            "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
            &[Reference(algorithm)],
        )
        .unwrap() else {
            panic!()
        };
        let aad = e.new_byte_array(b"test").unwrap();
        let input = e.new_byte_array(b"payload").unwrap();
        let call = |e: &mut Engine, mode: u32, input: u64| {
            invoke(
                e,
                Some(id),
                "init",
                "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
                &[Word(mode), Reference(key), Reference(spec)],
            )
            .unwrap();
            invoke(e, Some(id), "updateAAD", "([B)V", &[Reference(aad)]).unwrap();
            let Returned::Reference(output) =
                invoke(e, Some(id), "doFinal", "([B)[B", &[Reference(input)]).unwrap()
            else {
                panic!()
            };
            output
        };
        let ciphertext = call(&mut e, 1, input);
        let plaintext = call(&mut e, 2, ciphertext);
        assert_eq!(bytes(&e, plaintext).unwrap(), b"payload");
    }

    #[test]
    fn aes_gcm_known_answer_and_authenticated_output() {
        // NIST AES-GCM, 128-bit zero key, 96-bit zero IV and one zero block.
        let expected = [
            0x03, 0x88, 0xda, 0xce, 0x60, 0xb6, 0xa3, 0x92, 0xf3, 0x28, 0xc2, 0xb9, 0x71, 0xb2,
            0xfe, 0x78, 0xab, 0x6e, 0x47, 0xd4, 0x2c, 0xec, 0x13, 0xbd, 0xf5, 0x3a, 0x67, 0xb2,
            0x12, 0x57, 0xbd, 0xdf,
        ];
        let mut state = State::default();
        state
            .sessions
            .insert(1, Session::new(true, &[0; 16], [0; 12]).unwrap());
        assert_eq!(state.finish(1, vec![0; 16]).unwrap(), expected);
        assert!(state.finish(1, vec![0; 16]).is_err());
        state
            .sessions
            .insert(2, Session::new(true, &[0; 16], [0; 12]).unwrap());
        assert!(state.finish(2, vec![0; 16]).is_err());
        state
            .sessions
            .insert(3, Session::new(false, &[0; 16], [0; 12]).unwrap());
        assert_eq!(state.finish(3, expected.to_vec()).unwrap(), [0; 16]);
        let mut invalid = expected;
        invalid[31] ^= 1;
        assert!(state.finish(3, invalid.to_vec()).is_err());
    }
}
