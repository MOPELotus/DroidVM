//! Generate a version profile for a later stage to fill in.
use crate::{hash_reader, ApkError, ApkMeta};
use serde_json::{json, Value};
use std::{fs, path::Path};

/// The device hash is taken over the raw bytes of the input JSON file; the
/// caller writes `profiles/<version>/profile.json`.
pub fn generate(apk_meta: &ApkMeta, device_json_path: impl AsRef<Path>) -> Result<Value, ApkError> {
    let data = fs::read(device_json_path)?;
    let device: Value = serde_json::from_slice(&data)?;
    if !device.is_object() {
        return Err(ApkError::InvalidMeta(
            "device profile must be a JSON object".into(),
        ));
    }
    Ok(json!({
        "versionCode": apk_meta.version_code,
        "versionName": apk_meta.version_name,
        "package": apk_meta.package,
        "device_sha256": hash_reader(data.as_slice())?.1,
        "apk_sha256": apk_meta.apk_sha256,
        "registry": null,
        "segment_hashes": {},
        "verified": false
    }))
}
