//! Method tables shared by JNI lookup and DEX invocation.
use crate::java::bytecode::{Register, Returned};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

#[derive(Default)]
pub(crate) struct SecurityState {
    pub(super) java_digests: std::collections::HashMap<u64, (ring::digest::Context, u64)>,
    pub(super) mac_states: std::collections::HashMap<u64, (ring::hmac::Key, ring::hmac::Context)>,
    pub(super) ciphers: super::cipher::State,
    pub(super) key_store_aliases: Option<std::collections::HashMap<Vec<u16>, bool>>,
    pub(super) java_signature_keys: std::collections::HashMap<u64, [u8; 32]>,
    pub(super) java_signatures: std::collections::HashMap<u64, (Option<[u8; 32]>, Vec<u8>)>,
}

type Invocation = fn(&mut Engine, Option<u64>, &str, &str, &[Register]) -> Result<Returned, Error>;
macro_rules! providers {
    ($($module:ident),+) => {
        pub(in crate::java) fn definitions(owner:&str) -> impl Iterator<Item=Method> {
            std::iter::empty()$(.chain(super::$module::definitions(owner)))+
        }

        pub(in crate::java) fn resolve(e:&Engine, owner:&str, name:&str, desc:&str, is_static:bool) -> Result<Option<Invocation>,Error> {
            $(if super::$module::declared(e,owner,name,desc,is_static)? {
                return Ok(Some(super::$module::invoke));
            })+
            Ok(None)
        }
    };
}
providers!(
    calendar,
    time_zone,
    number_format,
    digest,
    mac,
    cipher,
    signature,
    key_store
);

pub(in crate::java) fn construct(
    e: &mut Engine,
    owner: &str,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    match owner {
        super::mac::KEY_SPEC => super::mac::constructor(e, receiver, args),
        super::cipher::SPEC => super::cipher::constructor(e, receiver, args),
        _ => Err(Error::InvalidJavaMethod(format!(
            "unknown constructor for {owner}"
        ))),
    }
}
