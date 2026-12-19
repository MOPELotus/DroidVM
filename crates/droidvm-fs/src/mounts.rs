//! Explicit guest-only files and directory inventories. Only a complete
//! directory can establish that an unlisted child is absent.
use std::{collections::BTreeMap, sync::Arc};

/// A read-only file whose bytes are requested explicitly by the opener.
/// Publication, lookup, and debugging never call the source.
pub trait FileSource: Send + Sync {
    fn read(&self) -> std::io::Result<Arc<[u8]>>;
}

type Entries = BTreeMap<Vec<u8>, Mounted>;

enum Root {
    Directory(Entries),
    LazyFile(Arc<dyn FileSource>),
}

#[derive(Default)]
pub struct Mounts(BTreeMap<Vec<u8>, Root>);

impl std::fmt::Debug for Mounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mounts")
            .field("roots", &self.0.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Mounted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Directory => f.write_str("Directory"),
            Self::Lazy(_) => f.write_str("Lazy"),
            Self::File(bytes) => f
                .debug_struct("File")
                .field("size", &bytes.len())
                .finish_non_exhaustive(),
        }
    }
}

#[derive(Clone)]
pub enum Mounted {
    Directory,
    File(Arc<[u8]>),
    Lazy(Arc<dyn FileSource>),
}

fn component(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..")
        && name.len() <= 255
        && !name.contains(&0)
        && !name.contains(&b'/')
}

fn beneath(path: &[u8], root: &[u8]) -> bool {
    path.strip_prefix(root)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(b"/"))
}

impl Mounts {
    /// Declared guest roots, including exact files, without loading any sources.
    pub fn roots(&self) -> impl Iterator<Item = &[u8]> {
        self.0.keys().map(Vec::as_slice)
    }

    /// Publish a directory atomically. Diagnostics omit guest paths.
    pub fn install(
        &mut self,
        root: &[u8],
        files: impl IntoIterator<Item = (Vec<u8>, Arc<[u8]>)>,
    ) -> Result<(), &'static str> {
        self.publish(
            root,
            files
                .into_iter()
                .map(|(name, bytes)| (name, Mounted::File(bytes))),
        )
    }

    /// Publish a complete directory without reading any of its file sources.
    pub fn install_lazy(
        &mut self,
        root: &[u8],
        files: impl IntoIterator<Item = (Vec<u8>, Arc<dyn FileSource>)>,
    ) -> Result<(), &'static str> {
        self.publish(
            root,
            files
                .into_iter()
                .map(|(name, source)| (name, Mounted::Lazy(source))),
        )
    }

    /// Publish one lazy file without claiming its parent directory or siblings.
    pub fn install_lazy_file(
        &mut self,
        path: &[u8],
        source: Arc<dyn FileSource>,
    ) -> Result<(), &'static str> {
        if !self.available(path) {
            return Err("invalid or overlapping guest file");
        }
        self.0.insert(path.to_vec(), Root::LazyFile(source));
        Ok(())
    }

    fn available(&self, root: &[u8]) -> bool {
        root.len() < 4096
            && root.starts_with(b"/")
            && root[1..].split(|&b| b == b'/').all(component)
            && ![b"/dev".as_slice(), b"/proc", b"/sys"]
                .iter()
                .any(|p| beneath(root, p))
            && !self.0.keys().any(|p| beneath(root, p) || beneath(p, root))
    }

    fn publish(
        &mut self,
        root: &[u8],
        files: impl Iterator<Item = (Vec<u8>, Mounted)>,
    ) -> Result<(), &'static str> {
        if !self.available(root) {
            return Err("invalid or overlapping guest directory");
        }
        let mut entries = Entries::new();
        for (name, data) in files {
            if !component(&name)
                || root.len() + 1 + name.len() >= 4096
                || entries.insert(name, data).is_some()
            {
                return Err("invalid or duplicate guest filename");
            }
        }
        self.0.insert(root.to_vec(), Root::Directory(entries));
        Ok(())
    }

    /// A component after a known file, even a trailing slash, yields `ENOTDIR`.
    /// Parent traversal and relative paths require a wider namespace.
    pub fn lookup(&self, path: &[u8]) -> Option<Result<Mounted, u32>> {
        if !path.starts_with(b"/") {
            return None;
        }
        let mut current = Vec::new();
        let mut entries = None;
        let mut parts = path[1..].split(|&b| b == b'/').peekable();
        while let Some(part) = parts.next() {
            if matches!(part, b"" | b".") {
                continue;
            }
            if part == b".." {
                return None;
            }
            let file = if let Some(files) = entries {
                if part.len() > 255 {
                    return Some(Err(36));
                }
                let Some(entry) = Entries::get(files, part) else {
                    return Some(Err(2));
                };
                entry.clone()
            } else {
                current.push(b'/');
                current.extend_from_slice(part);
                match self.0.get(&current) {
                    None => continue,
                    Some(Root::Directory(files)) => {
                        entries = Some(files);
                        continue;
                    }
                    Some(Root::LazyFile(source)) => Mounted::Lazy(Arc::clone(source)),
                }
            };
            return Some(if parts.peek().is_none() {
                Ok(file)
            } else {
                Err(20)
            });
        }
        if entries.is_some() {
            return Some(Ok(Mounted::Directory));
        }
        // No published root was entered, yet a deeper root may name this path
        // as an ancestor: `/system` exists because `/system/bin` is a root. A
        // parent directory is still a directory, so report it rather than
        // leaving the path unmodeled.
        if self.0.keys().any(|root| {
            root.len() > current.len()
                && root.starts_with(&current)
                && root.get(current.len()) == Some(&b'/')
        }) {
            return Some(Ok(Mounted::Directory));
        }
        // The three virtual filesystems exist on every device and cannot be
        // published as roots: `available` reserves them so no caller can make
        // them writable. Their own directory entries are answered here, while
        // `open_path` still owns what lives inside them.
        // Their common parent exists even before any user mount is published.
        if matches!(current.as_slice(), b"" | b"/dev" | b"/proc" | b"/sys") {
            return Some(Ok(Mounted::Directory));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Source(AtomicUsize);

    impl FileSource for Source {
        fn read(&self) -> std::io::Result<Arc<[u8]>> {
            if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                return Err(std::io::Error::other("unavailable"));
            }
            Ok(Arc::from(b"bytes".as_slice()))
        }
    }

    #[test]
    fn virtual_directories_imply_root_even_without_user_mounts() {
        let mounts = Mounts::default();
        for path in [b"/dev".as_slice(), b"/proc", b"/sys", b"/", b"//./"] {
            assert!(
                matches!(mounts.lookup(path), Some(Ok(Mounted::Directory))),
                "{path:?}"
            );
        }
        assert!(mounts.lookup(b"/unknown").is_none());
        assert!(mounts.lookup(b"/..").is_none());
        assert!(mounts.lookup(b".").is_none());
    }

    #[test]
    fn lookup_and_debug_do_not_read_sources_or_disclose_names() {
        let source = Arc::new(Source(AtomicUsize::new(0)));
        let file: Arc<dyn FileSource> = source.clone();
        let mut mounts = Mounts::default();
        mounts
            .install_lazy(b"/private", [(b"item".to_vec(), file.clone())])
            .unwrap();

        assert!(matches!(
            mounts.lookup(b"/private/"),
            Some(Ok(Mounted::Directory))
        ));
        assert!(matches!(mounts.lookup(b"/private/other"), Some(Err(2))));
        assert!(matches!(mounts.lookup(b"/private/item/"), Some(Err(20))));
        let entry = mounts.lookup(b"/private/./item").unwrap().unwrap();
        assert_eq!(format!("{entry:?}"), "Lazy");
        assert!(!format!("{mounts:?}").contains("private"));
        assert_eq!(source.0.load(Ordering::Relaxed), 0);

        let Mounted::Lazy(first) = entry else {
            panic!()
        };
        assert!(Arc::ptr_eq(&file, &first));
        assert!(first.read().is_err());
        let Mounted::Lazy(second) = mounts.lookup(b"/private/item").unwrap().unwrap() else {
            panic!()
        };
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(&*second.read().unwrap(), b"bytes");
        assert_eq!(source.0.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn exact_file_exposes_ancestors_but_not_siblings_or_traversal_through_it() {
        let source = Arc::new(Source(AtomicUsize::new(0)));
        let file: Arc<dyn FileSource> = source.clone();
        let mut mounts = Mounts::default();
        mounts
            .install_lazy_file(b"/app/base.apk", file.clone())
            .unwrap();
        for path in [b"/app".as_slice(), b"/app/."] {
            assert!(matches!(mounts.lookup(path), Some(Ok(Mounted::Directory))));
        }
        for path in [
            b"/app/other".as_slice(),
            b"/ap",
            b"/app/base.apk.bak",
            b"/app/../app/base.apk",
            b"app/base.apk",
        ] {
            assert!(mounts.lookup(path).is_none());
        }
        for path in [
            b"/app/base.apk/".as_slice(),
            b"/app/base.apk/.",
            b"/app/base.apk/..",
            b"/app//./base.apk/entry",
        ] {
            assert!(matches!(mounts.lookup(path), Some(Err(20))));
        }
        let Some(Ok(Mounted::Lazy(found))) = mounts.lookup(b"//./app//./base.apk") else {
            panic!()
        };
        assert!(Arc::ptr_eq(&found, &file));
        assert!(!format!("{mounts:?}").contains("base.apk"));
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn exact_files_and_directories_reject_overlap_in_both_orders() {
        let file: Arc<dyn FileSource> = Arc::new(Source(AtomicUsize::new(0)));
        let mut mounts = Mounts::default();
        mounts
            .install_lazy_file(b"/app/base", file.clone())
            .unwrap();
        for path in [b"/app".as_slice(), b"/app/base", b"/app/base/sub"] {
            assert!(mounts.install(path, []).is_err());
            let other = Arc::new(Source(AtomicUsize::new(0)));
            assert!(mounts.install_lazy_file(path, other).is_err());
        }
        assert!(matches!(mounts.lookup(b"/app/base"),
            Some(Ok(Mounted::Lazy(found))) if Arc::ptr_eq(&found, &file)));
        mounts
            .install_lazy_file(b"/app/base.apk", file.clone())
            .unwrap();
        mounts.install_lazy(b"/app/lib/arm64", []).unwrap();
        for path in [
            b"/app/lib".as_slice(),
            b"/app/lib/arm64",
            b"/app/lib/arm64/a",
        ] {
            assert!(mounts.install_lazy_file(path, file.clone()).is_err());
        }
        assert!(matches!(
            mounts.lookup(b"/app/lib"),
            Some(Ok(Mounted::Directory))
        ));
        assert!(mounts.lookup(b"/app/lib/other").is_none());
        assert!(matches!(mounts.lookup(b"/app/lib/arm64/a"), Some(Err(2))));
        assert!(matches!(
            mounts.lookup(b"/app/base.apk"),
            Some(Ok(Mounted::Lazy(_)))
        ));
    }

    #[test]
    fn exact_files_require_normalized_paths_within_guest_limits() {
        let file: Arc<dyn FileSource> = Arc::new(Source(AtomicUsize::new(0)));
        let mut mounts = Mounts::default();
        for invalid in [
            b"".as_slice(),
            b"/",
            b"relative",
            b"/dev",
            b"/sys/kernel",
            b"/proc/self",
            b"/app//x",
            b"/app/./x",
            b"/app/../x",
            b"/app/x/",
            b"/app/x\0",
        ] {
            assert!(mounts.install_lazy_file(invalid, file.clone()).is_err());
        }
        let mut path = vec![b'/'];
        path.extend_from_slice(&[b'x'; 256]);
        assert!(mounts.install_lazy_file(&path, file.clone()).is_err());
        path.pop();
        let mut long = path.repeat(16);
        assert_eq!(long.len(), 4096);
        assert!(mounts.install_lazy_file(&long, file.clone()).is_err());
        long.pop();
        mounts.install_lazy_file(&long, file).unwrap();
        assert!(matches!(mounts.lookup(&long), Some(Ok(Mounted::Lazy(_)))));
    }

    #[test]
    fn lazy_and_eager_mounts_share_validation_and_publish_atomically() {
        let source = Arc::new(Source(AtomicUsize::new(0)));
        let file: Arc<dyn FileSource> = source.clone();
        let mut mounts = Mounts::default();
        let item = || (b"item".to_vec(), file.clone());
        for root in [
            b"/proc/demo".as_slice(),
            b"/dev",
            b"/sys",
            b"relative",
            b"/bad/..",
        ] {
            assert!(mounts.install_lazy(root, [item()]).is_err());
        }
        for name in [b"item".as_slice(), b"bad/name", b"..", b""] {
            assert!(mounts
                .install_lazy(b"/test", [item(), (name.to_vec(), file.clone())])
                .is_err());
            assert!(mounts.lookup(b"/test/item").is_none());
        }
        let bytes: Arc<[u8]> = Arc::from(b"resident".as_slice());
        mounts
            .install(b"/test", [(b"item".to_vec(), bytes.clone())])
            .unwrap();
        assert!(mounts.install_lazy(b"/test/sub", [item()]).is_err());
        mounts.install_lazy(b"/second/sub", [item()]).unwrap();
        assert!(mounts.install(b"/second", []).is_err());
        assert!(
            matches!(mounts.lookup(b"/test/item"), Some(Ok(Mounted::File(data))) if Arc::ptr_eq(&data, &bytes))
        );
        assert!(matches!(
            mounts.lookup(b"/second/sub/item"),
            Some(Ok(Mounted::Lazy(_)))
        ));
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
    }
}
