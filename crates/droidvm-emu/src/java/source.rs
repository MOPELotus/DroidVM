//! Immutable, hash-verified DEX ownership for per-file reference indices.
use crate::Error;
use droidvm_apk::dex::Dex;
use std::sync::Arc;
#[derive(Debug)]
pub(super) struct Source {
    pub entry: String,
    pub sha256: String,
    bytes: Arc<[u8]>,
}
impl Source {
    #[cfg(test)]
    pub fn verified(entry: String, sha256: &str, bytes: Vec<u8>) -> Result<Self, Error> {
        let source = Self::from_bytes(entry, bytes)?;
        if source.sha256 != sha256 {
            return Err(Error::InvalidJavaMethod(
                "declaration DEX hash mismatch".into(),
            ));
        }
        Ok(source)
    }
    pub fn from_bytes(entry: String, bytes: Vec<u8>) -> Result<Self, Error> {
        let sha256 = super::digest(bytes.as_slice())?;
        Dex::parse(&bytes).map_err(|error| Error::InvalidJavaMethod(error.to_string()))?;
        Ok(Self {
            entry,
            sha256,
            bytes: bytes.into(),
        })
    }
    pub fn dex(&self) -> Result<Dex<'_>, Error> {
        Dex::parse(&self.bytes).map_err(|error| Error::InvalidJavaMethod(error.to_string()))
    }
    pub fn same_file(&self, other: &Self) -> bool {
        self.entry == other.entry && self.sha256 == other.sha256
    }
}
