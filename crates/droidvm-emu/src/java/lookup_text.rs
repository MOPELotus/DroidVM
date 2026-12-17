//! Strict, bounded JNI name/signature decoding, shared by method and field queries.
use crate::{Engine, Error};
pub(super) fn read(
    engine: &Engine,
    pointer: u64,
    invalid: fn(&str) -> Error,
) -> Result<String, Error> {
    let mut bytes = Vec::new();
    for offset in 0..4096_u64 {
        let address = pointer
            .checked_add(offset)
            .ok_or_else(|| invalid("JNI lookup string address overflow"))?;
        let byte = engine.read(address, 1)?[0];
        if byte == 0 {
            let units = droidvm_apk::mutf8::decode(&bytes)
                .map_err(|_| invalid("invalid JNI lookup MUTF-8"))?;
            return String::from_utf16(&units)
                .map_err(|_| invalid("unsupported surrogate in JNI lookup text"));
        }
        bytes.push(byte);
    }
    Err(invalid("unterminated or excessive JNI lookup string"))
}
