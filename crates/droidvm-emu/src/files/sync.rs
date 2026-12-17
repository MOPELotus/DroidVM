//! Android 16 bionic SYSCALLS.TXT:148–149 and android16-6.12
//! include/uapi/asm-generic/unistd.h:218–221, fs/sync.c:180–195,211–230.
use super::{Abi, Engine, Error, Target};

pub(super) fn call(e: &mut Engine, fd: i32, abi: Abi) -> Result<(), Error> {
    let Some(descriptor) = e.descriptors.get(fd) else {
        return abi.failure(e, 9);
    };
    match descriptor.target {
        Target::Writable => {
            // Like shmem_file_operations (mm/shmem.c:4957–4967) using
            // noop_fsync (fs/libfs.c:1589–1596), all data and metadata
            // are already in the volatile store. Acquire its mutex and
            // verify the open inode, even if its name has been removed.
            if e.descriptors.writable_length(fd).is_none() {
                return abi.failure(e, 5);
            }
            e.set_ret(0)
        }
        Target::Standard(_) | Target::Null | Target::Urandom => abi.failure(e, 22),
        _ => Err(Error::UnsupportedImport(
            "sync on unmodeled guest filesystem".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        clocks,
        files::{
            open_path,
            test_support::{errno, raw, wrapper},
        },
    };
    #[test]
    fn both_sync_modes_observe_open_inodes_without_moving_the_cursor() {
        let mut e = Engine::new().unwrap();
        let path = "/data/test";
        e.mount_writable(b"/data").unwrap();
        e.seed_writable_file(path, b"abc").unwrap();
        let fd = open_path(&mut e, path.as_bytes(), 2).unwrap().unwrap() as u64;
        let ro = open_path(&mut e, path.as_bytes(), 0).unwrap().unwrap() as u64;
        clocks::set_errno(&mut e, 71).unwrap();
        assert_eq!(wrapper(&mut e, "lseek", &[fd, 1, 0]), 1);
        assert_eq!(wrapper(&mut e, "fsync", &[fd]), 0);
        assert_eq!(wrapper(&mut e, "fdatasync", &[ro]), 0);
        e.writable_root(path.as_bytes())
            .unwrap()
            .unlink(path.as_bytes())
            .unwrap();
        for nr in [82, 83] {
            assert_eq!(raw(&mut e, nr, [fd]), 0);
            assert_eq!(raw(&mut e, nr, [999]) as i64, -9);
            assert_eq!(raw(&mut e, nr, [1]) as i64, -22);
        }
        assert_eq!(wrapper(&mut e, "lseek", &[fd, 0, 1]), 1);
        assert_eq!(errno(&e), 71);
        assert_eq!(wrapper(&mut e, "close", &[fd]), 0);
        assert_eq!(wrapper(&mut e, "fdatasync", &[fd]), u64::MAX);
        assert_eq!(errno(&e), 9);
    }
}
