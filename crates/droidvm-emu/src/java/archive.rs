//! A private APK snapshot provides stable bytes for lazy DEX dependencies.
use super::source::Source;
use crate::{Engine, Error};
use droidvm_apk::resources::{
    ApplicationMetadata, ApplicationResources, Directory, FrameworkTable,
};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Weak},
};
const MAX_APK: u64 = 1024 * 1024 * 1024;
const MAX_DEX: u64 = 128 * 1024 * 1024;
const MAX_TOTAL_DEX: u64 = 512 * 1024 * 1024;
// Only the verified snapshot's successfully visited prefix is indexed.
// Limits bound both hash table entries and descriptor storage across all DEX.
// An oversized class path still works by searching its remaining files linearly.
const MAX_NAMES: usize = 512 * 1024;
const MAX_NAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct ClassIndex {
    first: HashMap<Box<str>, (usize, usize)>,
    name_bytes: usize,
    entry: usize,
    next: usize,
}

impl ClassIndex {
    fn record(&mut self, name: String) -> bool {
        if !self.first.contains_key(name.as_str()) {
            if self.first.len() >= MAX_NAMES || name.len() > MAX_NAME_BYTES - self.name_bytes {
                return false;
            }
            self.name_bytes += name.len();
            self.first
                .insert(name.into_boxed_str(), (self.entry, self.next));
        }
        self.next += 1;
        true
    }
}

struct Contents {
    zip: zip::ZipArchive<File>,
    // try_clone shares the seek cursor. Both views stay under the same lock.
    snapshot: File,
    resources: Option<(ApplicationMetadata, Arc<Directory>)>,
    bytes: Option<Weak<[u8]>>,
    cached: HashMap<String, Weak<Source>>,
}
pub(super) struct Archive {
    pub(super) package_meta: Result<droidvm_apk::ApkMeta, String>,
    entries: Vec<String>,
    contents: Mutex<Contents>,
    index: Mutex<ClassIndex>,
}
impl std::fmt::Debug for Archive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Archive")
            .field("dex_entries", &self.entries)
            .finish_non_exhaustive()
    }
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}
fn ordinal(name: &str) -> Option<u32> {
    if name == "classes.dex" {
        return Some(1);
    }
    let number = name.strip_prefix("classes")?.strip_suffix(".dex")?;
    let value = number.parse::<u32>().ok()?;
    (value >= 2 && value.to_string() == number).then_some(value)
}
impl Archive {
    pub fn open(path: &Path, expected_sha256: &str) -> Result<Self, Error> {
        let input = File::open(path)?;
        if input.metadata()?.len() > MAX_APK {
            return Err(invalid("APK exceeds snapshot limit"));
        }
        let mut snapshot = tempfile::tempfile()?;
        let copied = std::io::copy(&mut input.take(MAX_APK + 1), &mut snapshot)?;
        if copied > MAX_APK {
            return Err(invalid("APK exceeds snapshot read limit"));
        }
        snapshot.seek(SeekFrom::Start(0))?;
        if super::digest(&mut snapshot)? != expected_sha256 {
            return Err(invalid("declaration APK hash mismatch"));
        }
        snapshot.seek(SeekFrom::Start(0))?;
        let mut zip = droidvm_apk::open_unique(snapshot.try_clone()?)
            .map_err(|error| invalid(&error.to_string()))?;
        let mut entries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut total = 0_u64;
        for index in 0..zip.len() {
            let entry = zip
                .by_index(index)
                .map_err(|error| invalid(&error.to_string()))?;
            let Some(number) = ordinal(entry.name()) else {
                continue;
            };
            if !seen.insert(entry.name().to_owned()) {
                return Err(invalid("duplicate APK DEX entry"));
            }
            total = total
                .checked_add(entry.size())
                .ok_or_else(|| invalid("DEX sizes overflow"))?;
            if entry.size() > MAX_DEX || total > MAX_TOTAL_DEX || entries.len() >= 256 {
                return Err(invalid("APK DEX resource limit exceeded"));
            }
            entries.push((number, entry.name().to_owned()));
        }
        entries.sort_unstable();
        // Android 16 ART libdexfile/dex/dex_file_loader.cc:382–401 stops
        // at the first absent ZIP member, even when later DEX names exist.
        if let Some(gap) = entries
            .iter()
            .enumerate()
            .position(|(i, (ordinal, _))| *ordinal as usize != i + 1)
        {
            entries.truncate(gap);
        }
        Ok(Self {
            // Only retain manifest data for the same verified bytes.
            // DEX-only archives need no package metadata.
            package_meta: droidvm_apk::Apk::open(path)
                .map_err(|err| err.to_string())
                .and_then(|apk| {
                    if apk.meta.apk_sha256 == expected_sha256 {
                        Ok(apk.meta)
                    } else {
                        Err("APK metadata hash mismatch".into())
                    }
                }),
            entries: entries.into_iter().map(|(_, name)| name).collect(),
            index: Mutex::default(),
            contents: Mutex::new(Contents {
                zip,
                snapshot,
                resources: None,
                bytes: None,
                cached: HashMap::new(),
            }),
        })
    }
    pub(super) fn application_resources(
        &self,
        package: &str,
        framework: Option<&FrameworkTable>,
    ) -> Result<(ApplicationResources, Arc<Directory>), Error> {
        let (refs, table) = self.application_metadata(package, framework)?;
        let table =
            table.ok_or_else(|| Error::DeviceProfile("APK has no resource package".into()))?;
        Ok((refs.resources, table))
    }

    pub(super) fn application_metadata(
        &self,
        package: &str,
        framework: Option<&FrameworkTable>,
    ) -> Result<(ApplicationMetadata, Option<Arc<Directory>>), Error> {
        let mut contents = self.contents.lock();
        if let Some((refs, table)) = &contents.resources {
            if table.package != package {
                return Err(Error::DeviceProfile("APK resource package mismatch".into()));
            }
            refs.resources
                .validate(Some(table), framework)
                .map_err(|error| Error::DeviceProfile(error.to_string()))?;
            return Ok((refs.clone(), Some(Arc::clone(table))));
        }
        let (refs, table) = droidvm_apk::resources::application_details_with_framework(
            &mut contents.zip,
            package,
            framework,
        )
        .map_err(|error| Error::DeviceProfile(error.to_string()))?;
        let table = table.map(Arc::new);
        if let Some(table) = &table {
            contents.resources = Some((refs.clone(), Arc::clone(table)));
        }
        Ok((refs, table))
    }

    pub(super) fn has_asset(&self, name: &str) -> bool {
        self.contents.lock().zip.index_for_name(name).is_some()
    }

    pub(super) fn xml_resource(
        &self,
        table: &Arc<Directory>,
        id: u32,
        density: u16,
        locale: Option<droidvm_apk::resources::ResourceLocale>,
    ) -> Result<droidvm_apk::resources::XmlDocument, Error> {
        let mut contents = self.contents.lock();
        if !contents
            .resources
            .as_ref()
            .is_some_and(|(_, cached)| Arc::ptr_eq(cached, table))
        {
            return Err(invalid(
                "XML resource table does not belong to installed APK",
            ));
        }
        table
            .read_xml_document(&mut contents.zip, id, density, 36, locale)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn application_version(&self) -> Result<droidvm_apk::ApplicationVersion, Error> {
        droidvm_apk::application_version(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn default_device_storage(&self) -> Result<Option<bool>, Error> {
        droidvm_apk::default_device_storage(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn default_process_providers(
        &self,
        package: &str,
    ) -> Result<Vec<droidvm_apk::ProviderEntry>, Error> {
        droidvm_apk::default_process_providers(&mut self.contents.lock().zip, package)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn services(&self) -> Result<Vec<droidvm_apk::ServiceEntry>, Error> {
        droidvm_apk::application_services(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn providers(&self) -> Result<Vec<droidvm_apk::ProviderEntry>, Error> {
        droidvm_apk::application_providers(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn application_entry(&self) -> Result<droidvm_apk::ApplicationEntry, Error> {
        droidvm_apk::application_entry(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))
    }

    pub(super) fn application_loader(&self, prefix: &str) -> Result<bool, Error> {
        let (package, supported) = droidvm_apk::application_loader(&mut self.contents.lock().zip)
            .map_err(|error| Error::DeviceProfile(error.to_string()))?;
        if format!("{}/", package.replace('.', "/")) != prefix || package.contains('/') {
            return Err(Error::DeviceProfile(
                "APK application package mismatch".into(),
            ));
        }
        Ok(supported)
    }

    // This dependency stays inside the verified snapshot. Never search an
    // external directory, a different ABI or an arbitrary DT_NEEDED path.
    pub(super) fn ndk_compat(&self) -> Result<Vec<u8>, Error> {
        const MAX_SIZE: u64 = 128 * 1024 * 1024;
        let mut contents = self.contents.lock();
        let entry = contents
            .zip
            .by_name("lib/arm64-v8a/libndk_compat.so")
            .map_err(|_| Error::DeviceProfile("missing ARM64 libndk_compat.so".into()))?;
        let size = entry.size();
        if size == 0 || size > MAX_SIZE {
            return Err(Error::DeviceProfile("invalid libndk_compat.so size".into()));
        }
        let mut bytes = Vec::new();
        entry.take(size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size {
            return Err(Error::DeviceProfile(
                "libndk_compat.so size mismatch".into(),
            ));
        }
        Ok(bytes)
    }

    /// Compare one native library against the primary ABI entry inside the
    /// verified snapshot. Only the standard `lib/arm64-v8a/<name>` layout is
    /// accepted; no other ABI, directory or host path is searched.
    pub(super) fn verified_library(&self, name: &str, candidate: &[u8]) -> Result<(), Error> {
        crate::elf::validate_library_name(name)?;
        let source = format!("lib/arm64-v8a/{name}");
        let mismatch = || Error::DeviceProfile(format!("{name} differs from the verified APK"));
        let mut contents = self.contents.lock();
        let mut entry = contents.zip.by_name(&source).map_err(|_| {
            Error::DeviceProfile(format!("missing or invalid APK entry for {name}"))
        })?;
        if entry.size() != candidate.len() as u64 {
            return Err(mismatch());
        }
        let mut buffer = [0; 8192];
        for chunk in candidate.chunks(buffer.len()) {
            let block = &mut buffer[..chunk.len()];
            entry.read_exact(block)?;
            if block != chunk {
                return Err(mismatch());
            }
        }
        // Force EOF/CRC checks, including an overlong decompressed stream.
        if entry.read(&mut buffer[..1])? != 0 {
            return Err(mismatch());
        }
        Ok(())
    }

    // Explicit eager open for a standalone runtime. Metadata-only lookup
    // stays lazy. Refuse to publish a partial class path on any failure.
    pub(super) fn verified_dex_files(&self) -> Result<Vec<Arc<Source>>, Error> {
        if self.entries.is_empty() {
            return Err(invalid("APK class path has no primary DEX"));
        }
        self.entries
            .iter()
            .map(|entry| {
                let source = self.source(entry)?;
                source
                    .dex()?
                    .verify_checksum()
                    .map_err(|err| invalid(&format!("{entry}: {err}")))?;
                Ok(source)
            })
            .collect()
    }

    pub fn source(&self, name: &str) -> Result<Arc<Source>, Error> {
        if !self.entries.iter().any(|entry| entry == name) {
            return Err(invalid("DEX absent from APK class path"));
        }
        let mut contents = self.contents.lock();
        if let Some(source) = contents.cached.get(name).and_then(Weak::upgrade) {
            return Ok(source);
        }
        let mut bytes = Vec::new();
        contents
            .zip
            .by_name(name)
            .map_err(|error| invalid(&error.to_string()))?
            .take(MAX_DEX + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DEX {
            return Err(invalid("DEX exceeds read limit"));
        }
        let source = Arc::new(Source::from_bytes(name.into(), bytes)?);
        contents.cached.insert(name.into(), Arc::downgrade(&source));
        Ok(source)
    }
    pub(super) fn find_class(
        &self,
        descriptor: &str,
    ) -> Result<Option<(droidvm_apk::dex::Class, Arc<Source>)>, Error> {
        let mut index = self.index.lock();
        if let Some(&(entry, position)) = index.first.get(descriptor) {
            drop(index);
            let source = self.source(&self.entries[entry])?;
            return Self::decode(source, position).map(Some);
        }

        // Advance only after decoding a valid descriptor. A malformed descriptor
        // must keep blocking later lookups, but earlier names remain accessible.
        while let Some(entry) = self.entries.get(index.entry) {
            let source = self.source(entry)?;
            let dex = source.dex()?;
            while index.next < dex.class_count() {
                let position = index.next;
                let name = dex
                    .class_descriptor(position)
                    .map_err(|error| invalid(&error.to_string()))?;
                let matched = name == descriptor;
                if !index.record(name) {
                    let remaining = &self.entries[index.entry..];
                    drop(index);
                    return self.search_linear(remaining, descriptor);
                }
                if matched {
                    drop(index);
                    return Self::decode(source, position).map(Some);
                }
            }
            index.entry += 1;
            index.next = 0;
        }
        Ok(None)
    }

    fn decode(
        source: Arc<Source>,
        position: usize,
    ) -> Result<(droidvm_apk::dex::Class, Arc<Source>), Error> {
        let definition = source
            .dex()?
            .class_at(position)
            .map_err(|error| invalid(&error.to_string()))?;
        Ok((definition, source))
    }

    fn search_linear(
        &self,
        remaining: &[String],
        descriptor: &str,
    ) -> Result<Option<(droidvm_apk::dex::Class, Arc<Source>)>, Error> {
        for entry in remaining {
            let source = self.source(entry)?;
            let definition = source
                .dex()?
                .class(descriptor)
                .map_err(|error| invalid(&error.to_string()))?;
            if let Some(definition) = definition {
                return Ok(Some((definition, source)));
            }
        }
        Ok(None)
    }
}

pub(super) fn ensure_loaded(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if load_if_present(engine, name)? {
        Ok(())
    } else {
        Err(Error::JavaClassInitializationUnavailable(name.into()))
    }
}

// Only a complete search of a bound APK can report absence. An unconfigured
// class path, damaged DEX or unavailable bootstrap class remains a VM error.
pub(super) fn load_if_present(engine: &mut Engine, name: &str) -> Result<bool, Error> {
    if engine.java_methods.classes.contains_key(name) {
        return Ok(true);
    }
    if super::bootstrap::owns(name) {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    super::dex_file::check_lookup(engine)?;
    let archive = engine
        .java_methods
        .archive
        .clone()
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(name.into()))?;
    let Some((definition, source)) = archive.find_class(&format!("L{name};"))? else {
        return Ok(false);
    };
    let mut class = super::classes::RuntimeClass::new(definition)?;
    class.source = Some(source);
    // Loading retains default field values and does not execute initialization or create JNI IDs.
    engine.java_methods.classes.insert(name.into(), class);
    Ok(true)
}

#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod library_tests;
mod mount;
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Write;
    pub(in crate::java) fn apk(
        entries: &[(&str, Vec<u8>)],
    ) -> (tempfile::TempDir, std::path::PathBuf, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client.apk");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let hash = super::super::digest(File::open(&path).unwrap()).unwrap();
        (dir, path, hash)
    }
    #[test]
    fn snapshot_survives_input_replacement_and_loading_does_not_initialize_or_create_ids() {
        let (_dir, path, hash) = apk(&[("classes.dex", super::super::tests::minimal_dex())]);
        let archive = Arc::new(Archive::open(&path, &hash).unwrap());
        // First lazy DEX read happens after the original path is replaced.
        std::fs::write(&path, b"replacement").unwrap();
        let mut engine = Engine::new().unwrap();
        engine.java_methods.archive = Some(Arc::clone(&archive));
        ensure_loaded(&mut engine, "test/Class").unwrap();
        let class = &engine.java_methods.classes["test/Class"];
        assert_eq!(class.state, super::super::classes::State::Uninitialized);
        assert!(!class.static_values_applied);
        assert!(engine.java_methods.ids.is_empty());
        let source = Arc::clone(class.source.as_ref().unwrap());
        assert!(Arc::ptr_eq(
            &source,
            &archive.source("classes.dex").unwrap()
        ));
        ensure_loaded(&mut engine, "test/Class").unwrap();
        assert!(Arc::ptr_eq(
            &source,
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap()
        ));
        assert!(Archive::open(&path, &hash).is_err());
    }
    #[test]
    fn numeric_class_path_order_and_missing_class_are_explicit() {
        let bytes = super::super::tests::minimal_dex();
        let mut other = bytes.clone();
        let offset = other
            .windows(12)
            .position(|data| data == b"Ltest/Class;")
            .unwrap();
        other[offset..offset + 12].copy_from_slice(b"Ltest/Other;");
        let (_dir, path, hash) = apk(&[
            ("classes10.dex", bytes.clone()),
            ("classes2.dex", bytes),
            ("classes.dex", other),
        ]);
        let archive = Arc::new(Archive::open(&path, &hash).unwrap());
        assert_eq!(archive.entries, ["classes.dex", "classes2.dex"]);
        let mut engine = Engine::new().unwrap();
        engine.java_methods.archive = Some(archive);
        ensure_loaded(&mut engine, "test/Class").unwrap();
        assert_eq!(
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap()
                .entry,
            "classes2.dex"
        );
        let count = engine.java_methods.classes.len();
        assert!(matches!(
            ensure_loaded(&mut engine, "test/Missing"),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
        assert_eq!(engine.java_methods.classes.len(), count);
    }
    #[test]
    fn malformed_dex_and_hash_fail_without_publishing_a_class() {
        let (_dir, path, hash) = apk(&[("classes.dex", vec![0; 112])]);
        assert!(Archive::open(&path, &"0".repeat(64)).is_err());
        let archive = Arc::new(Archive::open(&path, &hash).unwrap());
        let mut engine = Engine::new().unwrap();
        engine.java_methods.archive = Some(archive);
        assert!(ensure_loaded(&mut engine, "test/Class").is_err());
        assert_eq!(
            engine.java_methods.classes.len(),
            super::super::bootstrap::initial_classes().len()
        );
    }
    #[test]
    fn bootstrap_definition_cannot_be_loaded_from_the_apk() {
        let mut bytes = super::super::tests::minimal_dex();
        let offset = bytes.len() as u32;
        bytes.push(18);
        bytes.extend_from_slice(b"Ljava/lang/Object;");
        bytes.push(0);
        bytes[112..116].copy_from_slice(&offset.to_le_bytes());
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        let (_dir, path, hash) = apk(&[("classes.dex", bytes)]);
        let mut engine = Engine::new().unwrap();
        engine.java_methods.archive = Some(Arc::new(Archive::open(&path, &hash).unwrap()));
        engine.java_methods.classes.remove("java/lang/Object");
        assert!(matches!(
            ensure_loaded(&mut engine, "java/lang/Object"),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
        assert!(!engine.java_methods.classes.contains_key("java/lang/Object"));
    }
    #[test]
    fn canonical_dex_names_and_archive_resource_limits_are_enforced() {
        for name in [
            "classes1.dex",
            "classes02.dex",
            "classesfoo.dex",
            "dir/classes.dex",
            "classes0.dex",
        ] {
            assert_eq!(ordinal(name), None);
        }
        assert_eq!(ordinal("classes10.dex"), Some(10));
        let names: Vec<String> = (2..=258).map(|n| format!("classes{n}.dex")).collect();
        let entries: Vec<_> = names
            .iter()
            .map(|name| (name.as_str(), Vec::new()))
            .collect();
        let (_dir, path, hash) = apk(&entries);
        assert!(Archive::open(&path, &hash).is_err());
    }
}
