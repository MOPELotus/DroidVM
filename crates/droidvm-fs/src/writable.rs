//! Explicit guest-writable storage. A caller declares one root directory; the
//! guest may create, read, write, truncate, rename and unlink regular files.
//!
//! Nothing here touches a host filesystem: bytes live in the VM until the
//! caller reads them back. Paths outside a declared root stay unmodeled, so a
//! guest cannot reach the host by guessing a name.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

/// Host-side ceiling for one writable file, independent of the descriptor
/// table limit. A guest write past it fails instead of growing without bound.
pub const MAX_WRITABLE_FILE: usize = 16 * 1024 * 1024;

/// Host-side ceiling for the whole writable store.
pub const MAX_WRITABLE_TOTAL: usize = 64 * 1024 * 1024;

mod file;
use file::File;
pub(crate) use file::Handle;

#[derive(Debug, Default)]
struct Store {
    directories: BTreeMap<Vec<u8>, u32>,
    files: BTreeMap<Vec<u8>, u64>,
    nodes: BTreeMap<u64, File>,
    next: u64,
    total: usize,
}

impl Store {
    fn lookup(&self, name: &[u8]) -> Result<u64, u32> {
        self.files.get(name).copied().ok_or(2)
    }

    fn validate_parent(&self, name: &[u8]) -> Result<(), u32> {
        if name
            .iter()
            .enumerate()
            .any(|(i, &c)| c == b'/' && self.files.contains_key(&name[..i]))
        {
            return Err(20);
        }
        Ok(())
    }

    // Nested files may have been seeded without declaring each ancestor.
    // Never replace such a subtree with a regular file.
    fn directory(&self, name: &[u8]) -> bool {
        if self.directories.contains_key(name) {
            return true;
        }
        let mut prefix = name.to_vec();
        prefix.push(b'/');
        self.files
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(key, _)| key.starts_with(&prefix))
            || self
                .directories
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&prefix))
    }
}

/// An explicitly declared writable directory subtree.
#[derive(Clone, Debug)]
pub struct Writable {
    root: Vec<u8>,
    store: Arc<Mutex<Store>>,
}

fn component(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..")
        && name.len() <= 255
        && !name.contains(&0)
        && !name.contains(&b'/')
}

impl Writable {
    /// Declare one writable root. The path must be absolute and free of empty,
    /// `.` and `..` components; `/dev`, `/proc` and `/sys` are never writable.
    pub fn new(root: &[u8]) -> Result<Self, &'static str> {
        if root.is_empty()
            || !root.starts_with(b"/")
            || root.len() >= 4096
            || !root[1..].split(|&b| b == b'/').all(component)
        {
            return Err("invalid writable root");
        }
        if [b"/dev".as_slice(), b"/proc", b"/sys"]
            .iter()
            .any(|p| root == *p || root.starts_with(p) && root.get(p.len()) == Some(&b'/'))
        {
            return Err("reserved guest path is not writable");
        }
        Ok(Self {
            root: root.to_vec(),
            store: Arc::new(Mutex::new(Store::default())),
        })
    }

    pub fn root(&self) -> &[u8] {
        &self.root
    }

    /// True when `path` is this root or lies beneath it.
    pub fn contains(&self, path: &[u8]) -> bool {
        path.strip_prefix(self.root.as_slice())
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(b"/"))
    }
    /// The relative path beneath the root, or `None` when `path` is outside it
    /// or is the root itself. Every component must be a plain name, so a
    /// nested path is modeled while `.` and `..` are not.
    fn name<'a>(&self, path: &'a [u8]) -> Option<&'a [u8]> {
        let suffix = path.strip_prefix(self.root.as_slice())?;
        let name = suffix.strip_prefix(b"/")?;
        (!name.is_empty() && name.split(|&b| b == b'/').all(component)).then_some(name)
    }

    /// True when `path` names a file at any depth beneath the root.
    pub fn is_direct_child(&self, path: &[u8]) -> bool {
        self.name(path).is_some()
    }

    /// True when `path` names an existing file beneath the root.
    pub fn has_file(&self, path: &[u8]) -> bool {
        let Some(name) = self.name(path) else {
            return false;
        };
        let Ok(store) = self.store.lock() else {
            return false;
        };
        store.files.contains_key(name)
    }

    /// True when `path` is a declared directory, or the root itself.
    pub fn is_directory(&self, path: &[u8]) -> bool {
        self.directory_permissions(path).is_some()
    }

    /// Permission bits for a writable directory, including a mount root.
    pub fn directory_permissions(&self, path: &[u8]) -> Option<u32> {
        if self.is_root(path) {
            return Some(Self::DEFAULT_DIRECTORY_PERMISSIONS);
        }
        let name = self.name(path)?;
        self.store.lock().ok()?.directories.get(name).copied()
    }

    pub const DEFAULT_DIRECTORY_PERMISSIONS: u32 = 0o700;

    /// Declare one directory beneath the root.
    ///
    /// A name that already holds a file is rejected, so a path never reports
    /// two kinds at once. The directory stores no bytes of its own.
    pub fn create_directory(&self, path: &[u8]) -> Result<(), u32> {
        self.create_directory_with_permissions(path, Self::DEFAULT_DIRECTORY_PERMISSIONS)
    }

    /// Store the final permission bits of a new directory. Declaring an
    /// existing directory again leaves its metadata intact.
    pub fn create_directory_with_permissions(
        &self,
        path: &[u8],
        permissions: u32,
    ) -> Result<(), u32> {
        if permissions & !0o7777 != 0 {
            return Err(22);
        }
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        store.validate_parent(name)?;
        if store.files.contains_key(name) {
            return Err(17);
        }
        store
            .directories
            .entry(name.to_vec())
            .or_insert(permissions);
        Ok(())
    }

    /// True when `path` is this root directory itself.
    pub fn is_root(&self, path: &[u8]) -> bool {
        path == self.root.as_slice()
    }

    /// Create a new file or replace the contents of a named regular file.
    /// Existing descriptors retain their cursor and observe the new contents.
    pub fn create(&self, path: &[u8], bytes: Vec<u8>) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        if bytes.len() > MAX_WRITABLE_FILE {
            return Err(27);
        }
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        store.validate_parent(name)?;
        store.insert(name.to_vec(), bytes)
    }

    /// Copy the current bytes of a file.
    pub fn read(&self, path: &[u8]) -> Option<Vec<u8>> {
        let name = self.name(path)?;
        let store = self.store.lock().ok()?;
        let id = store.files.get(name)?;
        Some(store.nodes.get(id)?.bytes.clone())
    }

    /// Overwrite a byte range, extending the file with zeros when needed.
    pub fn write_at(&self, path: &[u8], offset: usize, data: &[u8]) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        let id = store.lookup(name)?;
        store.write(id, offset, data)
    }

    /// Set the file length, zero-filling an extension.
    pub fn truncate(&self, path: &[u8], length: usize) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        let id = store.lookup(name)?;
        store.resize(id, length)?;
        Ok(())
    }

    /// Current file length, or `None` when the file does not exist.
    pub fn length(&self, path: &[u8]) -> Option<usize> {
        self.file_metadata(path).map(|(length, _)| length)
    }

    /// Newly created files start with owner-only read/write access.
    pub const DEFAULT_FILE_PERMISSIONS: u32 = 0o600;

    /// Size and permission bits of the named regular file under one store lock.
    pub fn file_metadata(&self, path: &[u8]) -> Option<(usize, u32)> {
        let name = self.name(path)?;
        let store = self.store.lock().ok()?;
        let id = store.files.get(name)?;
        let file = store.nodes.get(id)?;
        Some((file.bytes.len(), file.permissions))
    }

    /// Update mode bits of a regular file without creating or replacing it.
    /// Android 16 SQLiteOpenHelper.java:460–463 resets these after opening.
    pub fn set_file_permissions(&self, path: &[u8], permissions: u32) -> Result<(), u32> {
        if permissions & !0o7777 != 0 {
            return Err(22);
        }
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        store.validate_parent(name)?;
        if store.directory(name) {
            return Err(21);
        }
        let id = store.lookup(name)?;
        store.nodes.get_mut(&id).ok_or(5_u32)?.permissions = permissions;
        Ok(())
    }

    /// Atomically rename one regular file, replacing a regular destination.
    /// Both names must be in the same directory beneath this writable root.
    /// Open handles to a replaced file retain its data until the last close.
    pub fn rename(&self, from: &[u8], to: &[u8]) -> Result<(), u32> {
        let old = self.name(from).ok_or(2_u32)?;
        let new = self.name(to).ok_or(2_u32)?;
        let parent = |path: &[u8]| path.iter().rposition(|&b| b == b'/').map_or(0, |p| p + 1);
        if old[..parent(old)] != new[..parent(new)] {
            return Err(18);
        }
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        if store.directory(old) || store.directory(new) {
            return Err(21);
        }
        let id = store.lookup(old)?;
        if old == new {
            return Ok(());
        }
        // All validation precedes mutation. The lock covers both directory
        // entries and the display name read through /proc/self/fd.
        let name = new.to_vec();
        let key = name.clone();
        store.nodes.get_mut(&id).ok_or(5_u32)?.name = name;
        store.files.remove(old);
        if let Some(replaced) = store.files.insert(key, id) {
            store.detach(replaced);
        }
        Ok(())
    }

    /// Remove a regular file's directory entry. Existing opens remain usable.
    pub fn unlink(&self, path: &[u8]) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        if store.directory(name) {
            return Err(21);
        }
        let id = store.files.remove(name).ok_or(2_u32)?;
        store.detach(id);
        Ok(())
    }

    /// Every file name beneath the root, sorted.
    pub fn names(&self) -> Vec<Vec<u8>> {
        let Ok(store) = self.store.lock() else {
            return Vec::new();
        };
        store.files.keys().cloned().collect()
    }
}

#[cfg(test)]
mod rename_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_must_be_absolute_normal_and_never_reserved() {
        for root in [
            b"".as_slice(),
            b"relative",
            b"/data/../etc",
            b"/data//x",
            b"/data/./x",
            b"/dev",
            b"/dev/shm",
            b"/proc/self",
            b"/sys/fs",
        ] {
            assert!(Writable::new(root).is_err(), "accepted {root:?}");
        }
        assert!(Writable::new(b"/data/user/0/example.app/files").is_ok());
    }

    #[test]
    fn files_are_created_read_extended_and_truncated_without_host_access() {
        let writable = Writable::new(b"/data/files").unwrap();
        let path = b"/data/files/state.bin";
        assert!(!writable.has_file(path));
        assert_eq!(writable.read(path), None);
        assert_eq!(writable.length(path), None);

        writable.create(path, b"abc".to_vec()).unwrap();
        assert!(writable.has_file(path));
        assert_eq!(writable.read(path).unwrap(), b"abc");
        assert_eq!(writable.length(path), Some(3));

        // Writing past the end zero-fills the gap.
        writable.write_at(path, 5, b"z").unwrap();
        assert_eq!(writable.read(path).unwrap(), b"abc\0\0z");

        // Overwriting inside the file does not change its length.
        writable.write_at(path, 1, b"X").unwrap();
        assert_eq!(writable.read(path).unwrap(), b"aXc\0\0z");

        writable.truncate(path, 2).unwrap();
        assert_eq!(writable.read(path).unwrap(), b"aX");
        writable.truncate(path, 4).unwrap();
        assert_eq!(writable.read(path).unwrap(), b"aX\0\0");
        assert_eq!(writable.names(), vec![b"state.bin".to_vec()]);
    }

    #[test]
    fn paths_outside_the_root_or_with_traversal_are_rejected() {
        let writable = Writable::new(b"/data/files").unwrap();
        // Outside the root.
        assert_eq!(writable.create(b"/data/other/x", Vec::new()), Err(2));
        assert_eq!(writable.write_at(b"/etc/passwd", 0, b"x"), Err(2));
        // Traversal components are never resolved into a name.
        for path in [
            b"/data/files/../x".as_slice(),
            b"/data/files/./x",
            b"/data/files/a/../b",
            b"/data/files/a//b",
        ] {
            assert_eq!(
                writable.create(path, Vec::new()),
                Err(2),
                "accepted {path:?}"
            );
        }
        // The root itself is a directory, not a file name.
        assert_eq!(writable.create(b"/data/files", Vec::new()), Err(2));
        // A missing file cannot be written or truncated in place.
        assert_eq!(writable.write_at(b"/data/files/absent", 0, b"x"), Err(2));
        assert_eq!(writable.truncate(b"/data/files/absent", 0), Err(2));
        assert_eq!(writable.names(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn nested_paths_are_distinct_files_under_the_same_root() {
        let writable = Writable::new(b"/data/files").unwrap();
        writable
            .create(b"/data/files/a/b", b"nested".to_vec())
            .unwrap();
        writable.create(b"/data/files/b", b"flat".to_vec()).unwrap();
        assert_eq!(writable.read(b"/data/files/a/b").unwrap(), b"nested");
        assert_eq!(writable.read(b"/data/files/b").unwrap(), b"flat");
        // The directory component itself is not a file.
        assert_eq!(writable.read(b"/data/files/a"), None);
        assert_eq!(writable.length(b"/data/files/a"), None);
        assert_eq!(writable.names(), vec![b"a/b".to_vec(), b"b".to_vec()]);
    }

    #[test]
    fn size_limits_fail_instead_of_growing_without_bound() {
        let writable = Writable::new(b"/data/files").unwrap();
        let path = b"/data/files/big";
        assert_eq!(
            writable.create(path, vec![0; MAX_WRITABLE_FILE + 1]),
            Err(27)
        );
        writable.create(path, vec![0; 8]).unwrap();
        assert_eq!(writable.write_at(path, MAX_WRITABLE_FILE, b"x"), Err(27));
        assert_eq!(writable.truncate(path, MAX_WRITABLE_FILE + 1), Err(27));
        assert_eq!(writable.length(path), Some(8));
    }

    #[test]
    fn a_declared_directory_and_a_file_never_share_one_name() {
        let writable = Writable::new(b"/data/files").unwrap();
        // The root itself is a directory and has no storage of its own.
        assert!(writable.is_directory(b"/data/files"));
        assert!(!writable.has_file(b"/data/files"));
        assert_eq!(writable.create(b"/data/files", Vec::new()), Err(2));

        writable.create_directory(b"/data/files/mmkv").unwrap();
        assert!(writable.is_directory(b"/data/files/mmkv"));
        // A directory holds no bytes and is not readable as a file.
        assert!(!writable.has_file(b"/data/files/mmkv"));
        assert_eq!(writable.read(b"/data/files/mmkv"), None);
        assert_eq!(writable.length(b"/data/files/mmkv"), None);
        // A file must never replace a declared directory.
        assert_eq!(writable.create(b"/data/files/mmkv", b"x".to_vec()), Err(21));
        assert_eq!(writable.write_at(b"/data/files/mmkv", 0, b"x"), Err(2));
        assert!(writable.is_directory(b"/data/files/mmkv"));

        // A directory must never replace an existing file.
        writable
            .create(b"/data/files/state", b"abc".to_vec())
            .unwrap();
        assert_eq!(writable.create_directory(b"/data/files/state"), Err(17));
        assert_eq!(writable.read(b"/data/files/state").unwrap(), b"abc");
        assert!(!writable.is_directory(b"/data/files/state"));

        // Paths outside the root and traversal components stay unmodeled.
        assert_eq!(writable.create_directory(b"/data/other"), Err(2));
        assert_eq!(writable.create_directory(b"/data/files/../x"), Err(2));
        assert!(!writable.is_directory(b"/data/files/absent"));
        // A nested directory is a distinct name, not its parent.
        writable.create_directory(b"/data/files/mmkv/sub").unwrap();
        assert!(writable.is_directory(b"/data/files/mmkv/sub"));
        // `names()` keeps listing files only.
        assert_eq!(writable.names(), vec![b"state".to_vec()]);
    }

    #[test]
    fn replacing_a_file_reclaims_its_previous_length() {
        let writable = Writable::new(b"/data/files").unwrap();
        let path = b"/data/files/x";
        writable.create(path, vec![0; 1024]).unwrap();
        writable.create(path, vec![0; 8]).unwrap();
        assert_eq!(writable.length(path), Some(8));
        let store = writable.store.lock().unwrap();
        assert_eq!(store.total, 8);
    }
}
