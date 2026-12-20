//! APK metadata parsing and entry verification.
mod axml;
pub mod dex;
mod metadata_read;
pub mod mutf8;
pub mod profile;
pub mod resources;
mod zip_directory;
pub use zip_directory::open_unique;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use zip::ZipArchive;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_MANIFEST: u64 = 16 * 1024 * 1024;

/// Read the package and eligibility for the non-debuggable, default-loader profile
/// from the caller's existing APK snapshot.
pub fn application_loader<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<(String, bool), ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    let (meta, supported) = axml::parse_application(&bytes)?;
    Ok((meta.package, supported))
}

/// Literal attributes on the sole top-level `<application>` element.
/// Omitted attributes remain `None`. Relative class and process names keep
/// their original spelling until the caller resolves them in context.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApplicationEntry {
    pub name: Option<String>,
    pub process: Option<String>,
    pub app_component_factory: Option<String>,
}

/// Read the declared application entry from the existing APK snapshot.
/// Ambiguous declarations and unresolved resource references are errors.
pub fn application_entry<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<ApplicationEntry, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::application_entry(&bytes)
}

pub use axml::services::ServiceEntry;

/// Read direct service declarations in manifest order from one base APK.
/// Names and processes are expanded for explicit component lookup. This
/// does not match intents, grant permissions or start any services.
pub fn application_services<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Vec<ServiceEntry>, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::services::parse(&bytes)
}

/// Typed manifest values. Floats retain their exact IEEE 754 bits and
/// resource IDs remain distinct from integer literals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentValue {
    Text(String),
    Integer(i32),
    Boolean(bool),
    FloatBits(u32),
    Resource(u32),
}

pub use ComponentPresentation as ProviderPresentation;
pub use ComponentValue as ProviderValue;

/// Fields inherited from `PackageItemInfo` and `ComponentInfo`.
/// Resource IDs are unresolved. `attribution_tags` retains the literal until
/// the caller applies the framework's pipe-separated list rules.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ComponentPresentation {
    pub label: u32,
    pub non_localized_label: Option<String>,
    pub icon: u32,
    pub round_icon: u32,
    pub logo: u32,
    pub banner: u32,
    pub description: u32,
    pub attribution_tags: Option<String>,
}

/// A provider declared directly inside the application. Authorities are
/// separated by semicolons. Process names preserve manifest spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent Android ProviderInfo fields"
)]
pub struct ProviderEntry {
    pub name: String,
    pub authorities: String,
    pub presentation: ProviderPresentation,
    pub enabled: bool,
    /// Effective value, including the pre-API-17 target default.
    pub exported: bool,
    pub direct_boot_aware: bool,
    /// Effective permissions after provider and application inheritance.
    pub read_permission: Option<String>,
    pub write_permission: Option<String>,
    pub grant_uri_permissions: bool,
    pub force_uri_permissions: bool,
    pub syncable: bool,
    pub visible_to_instant_apps: bool,
    pub multiprocess: bool,
    pub process: Option<String>,
    pub init_order: i32,
    /// Declaration order breaks ties between equal Java String hashes in `ArrayMap`.
    pub meta_data_order: Vec<String>,
    pub meta_data: std::collections::BTreeMap<String, ProviderValue>,
}

/// Read providers for a normal, unlocked-user startup in declaration order.
/// Class names preserve manifest spelling. Resource IDs remain unresolved.
/// Use [`default_process_providers`] for the startup sequence.
pub fn application_providers<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Vec<ProviderEntry>, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::providers::parse(&bytes)
}

/// Select providers in Android 16 startup order for the named package's
/// default process. Class names are expanded to dotted binary names.
/// Assumes a fresh, single-APK install in an unlocked user with no component
/// overrides or shared UID. This does not query or modify a device.
pub fn default_process_providers<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    package: &str,
) -> Result<Vec<ProviderEntry>, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::providers::startup(&bytes, package)
}

/// Numeric SDK declarations for a primary APK with explicit min and target
/// levels. The build SDK and the device API level are independent inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationVersion {
    pub min_sdk: u32,
    pub target_sdk: u32,
    pub compile_sdk: Option<u32>,
    pub compile_codename: Option<String>,
    pub long_version_code: u64,
}

pub fn application_version<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<ApplicationVersion, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::application_version(&bytes)
}

/// Read the literal defaultToDeviceProtectedStorage declaration. The package
/// manager's effective policy and the choice of volume are separate inputs.
pub fn default_device_storage<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Option<bool>, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::default_device_storage(&bytes)
}

/// Read the explicit Android application extraction flag from a binary manifest.
/// Returns `None` when the sole application omits the attribute.
/// Ambiguous declarations and unresolved resource references are errors.
pub fn extract_native_libs<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Option<bool>, ApkError> {
    let bytes = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    axml::extract_native_libs(&bytes)
}

#[derive(Debug, thiserror::Error)]
pub enum ApkError {
    #[error("命令行参数错误：{0}")]
    InvalidArgument(String),
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP 读取失败：{0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("JSON 处理失败：{0}")]
    Json(#[from] serde_json::Error),
    #[error("APK 缺少文件：{0}")]
    Missing(String),
    #[error("无效 AXML：{0}")]
    Axml(String),
    #[error("目标已存在（请使用 --force）：{0}")]
    Exists(PathBuf),
    #[error("无效元数据：{0}")]
    InvalidMeta(String),
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApkMeta {
    pub package: String,
    pub version_name: String,
    pub version_code: u32,
    pub target_sdk_version: u32,
    pub apk_sha256: String,
}

/// Read manifest metadata from the caller's already hashed APK snapshot.
/// The supplied digest must be the SHA-256 of the same immutable ZIP bytes.
/// Use [`Apk::open`] to compute the digest when opening a file by path.
pub fn snapshot_metadata<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    apk_sha256: String,
) -> Result<ApkMeta, ApkError> {
    let manifest = metadata_read::read(archive, "AndroidManifest.xml", MAX_MANIFEST)?;
    let mut meta = axml::parse(&manifest)?;
    meta.apk_sha256 = apk_sha256;
    Ok(meta)
}

#[derive(Debug)]
pub struct Apk {
    archive: ZipArchive<fs::File>,
    pub meta: ApkMeta,
}
impl Apk {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ApkError> {
        use std::io::{Seek, SeekFrom};
        let mut file = fs::File::open(path)?;
        let apk_sha256 = hash_reader(&mut file)?.1;
        file.seek(SeekFrom::Start(0))?;
        let mut archive = open_unique(file)?;
        let meta = snapshot_metadata(&mut archive, apk_sha256)?;
        Ok(Self { archive, meta })
    }

    /// Byte-for-byte comparison of one APK entry against caller-supplied bytes.
    ///
    /// The entry must be a regular file inside this archive and must decompress
    /// to exactly `candidate`. Reading one byte past the declared length forces
    /// the CRC check, so an overlong stream cannot pass.
    pub fn entry_matches(&mut self, source: &str, candidate: &[u8]) -> Result<bool, ApkError> {
        const MAX_ENTRY: u64 = 128 * 1024 * 1024;
        let entry = self.archive.by_name(source).map_err(|err| match err {
            zip::result::ZipError::FileNotFound => ApkError::Missing(source.into()),
            other => ApkError::Zip(other),
        })?;
        let size = entry.size();
        if !entry.is_file() || size > MAX_ENTRY {
            return Err(ApkError::InvalidMeta(format!(
                "cannot verify APK entry {source}"
            )));
        }
        if size != candidate.len() as u64 {
            return Ok(false);
        }
        let mut entry = entry;
        let mut buffer = [0_u8; 8192];
        for chunk in candidate.chunks(buffer.len()) {
            let block = &mut buffer[..chunk.len()];
            entry.read_exact(block)?;
            if block != chunk {
                return Ok(false);
            }
        }
        Ok(entry.read(&mut buffer[..1])? == 0)
    }
}
pub(crate) fn hash_reader(mut reader: impl Read) -> Result<(u64, String), ApkError> {
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0_u8; 65536];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        hasher.update(&buffer[..count]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}
