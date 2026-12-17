//! Explicit guest installation of the verified APK's ARM64 library directory.
//! The caller supplies the installation path. APK entries never become host paths.
use super::Archive;
use crate::{Engine, Error};
use droidvm_fs::FileSource;
use parking_lot::Mutex;
use std::{
    io::{self, Read, Seek},
    sync::{Arc, Weak},
};

const PREFIX: &str = "lib/arm64-v8a/";
const MAX_LIBRARY: u64 = 128 * 1024 * 1024;
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

impl FileSource for Archive {
    fn read(&self) -> io::Result<Arc<[u8]>> {
        let mut contents = self.contents.lock();
        if let Some(bytes) = contents.bytes.as_ref().and_then(Weak::upgrade) {
            return Ok(bytes);
        }
        let file = &mut contents.snapshot;
        let len = file.metadata()?.len();
        if len > super::MAX_APK {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid APK size",
            ));
        }
        let mut data = Vec::new();
        data.try_reserve_exact(len as usize)
            .map_err(io::Error::other)?;
        data.resize(len as usize, 0);
        file.rewind()?;
        file.read_exact(&mut data)?;
        let bytes: Arc<[u8]> = data.into();
        contents.bytes = Some(Arc::downgrade(&bytes));
        Ok(bytes)
    }
}

struct Library {
    archive: Arc<Archive>,
    index: usize,
    size: u64,
    // An open description or surviving mmap keeps the uncompressed data alive.
    // Do not pin every library ever visited for the lifetime of the process.
    cache: Mutex<Option<Weak<[u8]>>>,
}

impl FileSource for Library {
    fn read(&self) -> io::Result<Arc<[u8]>> {
        let mut cache = self.cache.lock();
        if let Some(bytes) = cache.as_ref().and_then(Weak::upgrade) {
            return Ok(bytes);
        }
        let mut contents = self.archive.contents.lock();
        let entry = contents
            .zip
            .by_index(self.index)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "unreadable APK library"))?;
        let mut data = Vec::new();
        data.try_reserve_exact(self.size as usize + 1)
            .map_err(io::Error::other)?;
        // Read through EOF for CRC validation and reject oversized output.
        entry.take(self.size + 1).read_to_end(&mut data)?;
        if data.len() as u64 != self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "APK library size mismatch",
            ));
        }
        let bytes: Arc<[u8]> = data.into();
        *cache = Some(Arc::downgrade(&bytes));
        Ok(bytes)
    }
}

fn library_name(name: &str) -> bool {
    name.len() > 6
        && name.starts_with("lib")
        && name.as_bytes().ends_with(b".so")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

impl Engine {
    /// Publish only this guest filename. The verified private snapshot supplies
    /// both the file bytes and the DEX entries, even after host replacement.
    pub fn mount_apk_snapshot(&mut self, path: &str) -> Result<(), Error> {
        let archive = self
            .java_methods
            .archive
            .clone()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        self.check_read_only_mount(path.as_bytes())?;
        self.mounts
            .install_lazy_file(path.as_bytes(), archive)
            .map_err(|e| Error::DeviceProfile(e.into()))
    }

    /// Open only the installed snapshot for this VM's declaration archive.
    pub fn open_mounted_apk_dex_without_oat(&mut self, path: &str) -> Result<u64, Error> {
        self.require_mounted_apk(path)?;
        self.open_apk_dex_without_oat(path)
    }

    pub(in crate::java) fn require_mounted_apk(&self, path: &str) -> Result<(), Error> {
        let Some(Ok(droidvm_fs::Mounted::Lazy(source))) = self.mounts.lookup(path.as_bytes())
        else {
            return Err(Error::DeviceProfile(
                "expected a mounted APK snapshot".into(),
            ));
        };
        let expected: Arc<dyn FileSource> = self
            .java_methods
            .archive
            .clone()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        if !Arc::ptr_eq(&source, &expected) {
            return Err(Error::DeviceProfile(
                "APK snapshot identity mismatch".into(),
            ));
        }
        Ok(())
    }

    /// Expose extracted ARM64 libraries at an explicitly supplied guest directory.
    /// This indexes the snapshot and never loads or executes a native module.
    pub fn mount_apk_libraries(&mut self, directory: &[u8]) -> Result<usize, Error> {
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        let mut contents = archive.contents.lock();
        let zip = &mut contents.zip;
        let extract = droidvm_apk::extract_native_libs(zip)
            .map_err(|e| Error::DeviceProfile(e.to_string()))?;
        if extract != Some(true) {
            return Err(Error::DeviceProfile(
                "APK does not explicitly enable native extraction".into(),
            ));
        }
        let mut files = Vec::new();
        let mut total = 0;
        for index in 0..zip.len() {
            let entry = zip
                .by_index_raw(index)
                .map_err(|_| Error::DeviceProfile("invalid APK entry".into()))?;
            let Some(name) = entry.name().strip_prefix(PREFIX) else {
                continue;
            };
            if name.is_empty() && entry.is_dir() {
                continue;
            }
            let size = entry.size();
            if !library_name(name)
                || entry.name_raw() != entry.name().as_bytes()
                || entry.is_symlink()
                || size == 0
                || size > MAX_LIBRARY
                || total > MAX_TOTAL - size
                || files.len() >= MAX_ENTRIES
            {
                return Err(Error::DeviceProfile(
                    "unsupported ARM64 library inventory".into(),
                ));
            }
            total += size;
            let source: Arc<dyn FileSource> = Arc::new(Library {
                archive: Arc::clone(archive),
                index,
                size,
                cache: Mutex::default(),
            });
            files.push((name.as_bytes().to_vec(), source));
        }
        let count = files.len();
        if count == 0 {
            return Err(Error::DeviceProfile("empty ARM64 library inventory".into()));
        }
        drop(contents);
        self.check_read_only_mount(directory)?;
        self.mounts
            .install_lazy(directory, files)
            .map_err(|e| Error::DeviceProfile(e.into()))?;
        let origin: Arc<dyn FileSource> = archive.clone();
        self.apk_library_roots
            .insert(directory.to_vec(), Arc::downgrade(&origin));
        Ok(count)
    }

    pub(in crate::java) fn require_apk_library_root(&self, directory: &[u8]) -> Result<(), Error> {
        let invalid = || Error::DeviceProfile("unverified guest library path".into());
        let installed = self
            .apk_library_roots
            .get(directory)
            .and_then(Weak::upgrade)
            .ok_or_else(invalid)?;
        let current: Arc<dyn FileSource> = self.java_methods.archive.clone().ok_or_else(invalid)?;
        if !Arc::ptr_eq(&current, &installed) {
            return Err(invalid());
        }
        Ok(())
    }

    /// Read a library from this VM's installed archive. An identical filename
    /// or even identical bytes cannot establish provenance for another mount.
    pub fn installed_library_bytes(&mut self, path: &[u8]) -> Result<Arc<[u8]>, Error> {
        let invalid = || Error::DeviceProfile("unverified guest library path".into());
        let end = path.iter().rposition(|&b| b == b'/').ok_or_else(invalid)?;
        let name = std::str::from_utf8(&path[end + 1..]).map_err(|_| invalid())?;
        self.require_apk_library_root(&path[..end])?;
        if !library_name(name) {
            return Err(invalid());
        }
        // Mounts are immutable and reject overlapping inventories, so the
        // exact root and a single component identify this snapshot's entry.
        let fd = crate::files::open_path(self, path, 0)?.map_err(|_| invalid())?;
        let bytes = self.descriptors.regular_bytes(fd);
        if !self.descriptors.close(fd) {
            return Err(invalid());
        }
        bytes.ok_or_else(invalid)
    }
}
