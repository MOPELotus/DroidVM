//! Android 16 bionic/unlink.cpp:32–34 and android16-6.12
//! fs/namei.c:4509–4588. Only modeled guest mounts are mutable.
use super::{path_kind, with_path, Abi, Engine, Error, PathKind, AT_FDCWD};

pub(super) fn call(e: &mut Engine) -> Result<(), Error> {
    with_path(e, AT_FDCWD, e.reg(0)?, Abi::Libc, |e, raw| {
        let result = unlink(e, raw)?;
        match result {
            Ok(()) => e.set_ret(0),
            Err(errno) => Abi::Libc.failure(e, errno),
        }
    })
}

fn unlink(e: &Engine, raw: &[u8]) -> Result<Result<(), u32>, Error> {
    let end = raw.iter().rposition(|&b| b != b'/').map_or(1, |i| i + 1);
    let path = &raw[..end];
    if let Some(split) = path.iter().rposition(|&b| b == b'/') {
        let (parent, last) = (&path[..split], &path[split + 1..]);
        if matches!(last, b"." | b"..") {
            return Ok(Err(match path_kind(e, parent)? {
                Ok(PathKind::Directory) => 21,
                Ok(_) => 20,
                Err(errno) => errno,
            }));
        }
        // do_unlinkat requests a write on the parent before looking up the leaf.
        if let Some(node) = e.mounts.lookup(parent) {
            return Ok(Err(match node {
                Ok(droidvm_fs::Mounted::Directory) => 30,
                Ok(_) => 20,
                Err(errno) => errno,
            }));
        }
    }
    match path_kind(e, path)? {
        Err(errno) => Ok(Err(errno)),
        Ok(PathKind::Directory) => Ok(Err(21)),
        Ok(_) if end != raw.len() => Ok(Err(20)),
        Ok(PathKind::Regular | PathKind::Device) => {
            let store = e.writable_root(path).ok_or_else(|| {
                Error::UnsupportedImport("unlink outside modeled guest storage".into())
            })?;
            Ok(store.unlink(path))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::test_support::{errno, wrapper};

    #[test]
    fn unlink_detaches_only_the_guest_name_and_keeps_open_descriptions() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data").unwrap();
        e.seed_writable_file("/data/a", b"old").unwrap();
        let name = e.alloc_data(16, 8).unwrap();
        e.write(name, b"/data/a\0").unwrap();
        let fd = wrapper(&mut e, "open", &[name, 0]);
        assert_eq!(wrapper(&mut e, "unlink", &[name]), 0);
        assert_eq!(wrapper(&mut e, "unlink", &[name]), u64::MAX);
        assert_eq!(errno(&e), 2);
        e.seed_writable_file("/data/a", b"new").unwrap();
        assert_eq!(wrapper(&mut e, "read", &[fd, name, 3]), 3);
        assert_eq!(e.read(name, 3).unwrap(), b"old");
        assert_eq!(e.writable_file_bytes("/data/a").unwrap(), b"new");
    }

    #[test]
    fn directories_faults_and_read_only_parents_cannot_remove_files() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data").unwrap();
        e.mount_read_only(b"/ro", []).unwrap();
        e.seed_writable_file("/data/a", b"old").unwrap();
        assert_eq!(unlink(&e, b"/data/").unwrap(), Err(21));
        assert_eq!(unlink(&e, b"/data/..").unwrap(), Err(21));
        assert_eq!(unlink(&e, b"/data/a/").unwrap(), Err(20));
        assert_eq!(unlink(&e, b"/data/a/x").unwrap(), Err(20));
        assert_eq!(unlink(&e, b"/ro/missing").unwrap(), Err(30));
        assert!(unlink(&e, b"/unknown").is_err());
        assert_eq!(wrapper(&mut e, "unlink", &[0]), u64::MAX);
        assert_eq!(errno(&e), 14);
        assert_eq!(e.writable_file_bytes("/data/a").unwrap(), b"old");
    }
}
