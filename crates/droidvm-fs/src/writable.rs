//! Explicit guest-writable storage. A caller declares one root directory; the
//! guest may create, read, extend and truncate regular files beneath it.
//!
//! Nothing here touches a host filesystem: bytes live in the VM until the
//! caller reads them back. Paths outside a declared root stay unmodeled, so a
//! guest cannot reach the host by guessing a name.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

/// Host-side ceiling for one writable file, independent of the descriptor
/// table limit. A guest write past it fails instead of growing without bound.
pub const MAX_WRITABLE_FILE: usize = 16 * 1024 * 1024;

/// Host-side ceiling for the whole writable store.
pub const MAX_WRITABLE_TOTAL: usize = 64 * 1024 * 1024;

#[derive(Debug)]
struct File {
    bytes: Vec<u8>,
}

#[derive(Debug, Default)]
struct Store {
    /// Explicitly declared directories. A name is either a file or a
    /// directory, never both, so a guest cannot observe two kinds at one path.
    directories: BTreeSet<Vec<u8>>,
    files: BTreeMap<Vec<u8>, File>,
    total: usize,
}

impl Store {
    fn insert(&mut self, name: Vec<u8>, bytes: Vec<u8>) -> Result<(), u32> {
        // A declared directory owns this name: a file must never replace it.
        if self.directories.contains(&name) {
            return Err(21);
        }
        let added = bytes.len();
        let existing = self.files.get(&name).map_or(0, |file| file.bytes.len());
        // Replacing a file reclaims its old length.
        if self.total - existing + added > MAX_WRITABLE_TOTAL {
            return Err(28);
        }
        self.total = self.total - existing + added;
        self.files.insert(name, File { bytes });
        Ok(())
    }

    fn truncate(&mut self, name: &[u8], length: usize) -> Result<(), u32> {
        let Some(file) = self.files.get_mut(name) else {
            return Err(2);
        };
        if length > MAX_WRITABLE_FILE {
            return Err(27);
        }
        self.total = self.total - file.bytes.len() + length;
        file.bytes.resize(length, 0);
        Ok(())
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

    /// True when `path` names an existing file directly under the root.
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
        if self.is_root(path) {
            return true;
        }
        let Some(name) = self.name(path) else {
            return false;
        };
        let Ok(store) = self.store.lock() else {
            return false;
        };
        store.directories.contains(name)
    }

    /// Declare one directory beneath the root.
    ///
    /// A name that already holds a file is rejected, so a path never reports
    /// two kinds at once. The directory stores no bytes of its own.
    pub fn create_directory(&self, path: &[u8]) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        if store.files.contains_key(name) {
            return Err(17);
        }
        store.directories.insert(name.to_vec());
        Ok(())
    }

    /// True when `path` is this root directory itself.
    pub fn is_root(&self, path: &[u8]) -> bool {
        path == self.root.as_slice()
    }

    /// Create or replace a file with the given bytes.
    pub fn create(&self, path: &[u8], bytes: Vec<u8>) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        if bytes.len() > MAX_WRITABLE_FILE {
            return Err(27);
        }
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        store.insert(name.to_vec(), bytes)
    }

    /// Copy the current bytes of a file.
    pub fn read(&self, path: &[u8]) -> Option<Vec<u8>> {
        let name = self.name(path)?;
        let store = self.store.lock().ok()?;
        store.files.get(name).map(|file| file.bytes.clone())
    }

    /// Overwrite a byte range, extending the file with zeros when needed.
    pub fn write_at(&self, path: &[u8], offset: usize, data: &[u8]) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        let end = offset.checked_add(data.len()).ok_or(27_u32)?;
        if end > MAX_WRITABLE_FILE {
            return Err(27);
        }
        // Compute the growth before borrowing the file, so `total` and `files`
        // are never borrowed at the same time.
        let current = store.files.get(name).ok_or(2_u32)?.bytes.len();
        let grow = end.saturating_sub(current);
        if store.total + grow > MAX_WRITABLE_TOTAL {
            return Err(28);
        }
        let file = store.files.get_mut(name).ok_or(2_u32)?;
        if grow != 0 {
            file.bytes.resize(end, 0);
        }
        file.bytes[offset..end].copy_from_slice(data);
        store.total += grow;
        Ok(())
    }

    /// Set the file length, zero-filling an extension.
    pub fn truncate(&self, path: &[u8], length: usize) -> Result<(), u32> {
        let name = self.name(path).ok_or(2_u32)?;
        let mut store = self.store.lock().map_err(|_| 5_u32)?;
        store.truncate(name, length)
    }

    /// Current file length, or `None` when the file does not exist.
    pub fn length(&self, path: &[u8]) -> Option<usize> {
        let name = self.name(path)?;
        let store = self.store.lock().ok()?;
        store.files.get(name).map(|file| file.bytes.len())
    }

    /// Every file name directly under the root, sorted.
    pub fn names(&self) -> Vec<Vec<u8>> {
        let Ok(store) = self.store.lock() else {
            return Vec::new();
        };
        store.files.keys().cloned().collect()
    }
}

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
