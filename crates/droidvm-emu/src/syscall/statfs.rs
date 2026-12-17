//! Android 16 `statfs(2)` on LP64.
//!
//! `libc/include/sys/vfs.h` declares `struct statfs` as twelve `uint64_t`
//! slots for the LP64 ABI, with `fsid_t` occupying one of them:
//!
//! ```text
//! f_type, f_bsize, f_blocks, f_bfree, f_bavail, f_files, f_ffree,
//! f_fsid (two int32), f_namelen, f_frsize, f_flags, f_spare[4]
//! ```
//!
//! The values are device-specific, so a caller must supply them explicitly.
//! An unconfigured path fails instead of reporting an invented capacity.
use crate::{Engine, Error};

/// Guest-visible filesystem statistics for one mounted path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemStatistics {
    /// `f_type`, a `linux/magic.h` superblock magic.
    pub magic: u64,
    /// `f_bsize`, the preferred transfer block size.
    pub block_size: u64,
    /// `f_blocks`, total data blocks.
    pub blocks: u64,
    /// `f_bfree`, free blocks.
    pub free_blocks: u64,
    /// `f_bavail`, free blocks available to an unprivileged user.
    pub available_blocks: u64,
    /// `f_files`, total inodes.
    pub files: u64,
    /// `f_ffree`, free inodes.
    pub free_files: u64,
    /// `f_namelen`, maximum filename length.
    pub name_length: u64,
    /// `f_frsize`, the fragment size.
    pub fragment_size: u64,
    /// `f_flags`, mount flags.
    pub flags: u64,
}

/// LP64 `struct statfs` size: twelve eight-byte slots.
const STATFS_SIZE: usize = 120;

impl Engine {
    /// Bind the statistics reported for one guest path prefix.
    ///
    /// Nothing is defaulted: an unconfigured path keeps failing, so a guest
    /// can never observe an invented capacity.
    pub fn configure_filesystem_statistics(
        &mut self,
        path: &str,
        statistics: FilesystemStatistics,
    ) -> Result<(), Error> {
        if !path.starts_with('/') || path.contains('\0') {
            return Err(Error::DeviceProfile(
                "filesystem statistics path must be absolute".into(),
            ));
        }
        self.filesystem_statistics
            .try_reserve(1)
            .map_err(|_| Error::Allocation("filesystem statistics registry failed".into()))?;
        self.filesystem_statistics
            .insert(path.to_owned(), statistics);
        Ok(())
    }

    /// The longest configured prefix containing `path`, if any.
    pub(crate) fn filesystem_statistics_for(&self, path: &str) -> Option<&FilesystemStatistics> {
        self.filesystem_statistics
            .iter()
            .filter(|(root, _)| {
                path == root.as_str()
                    || path
                        .strip_prefix(root.as_str())
                        .is_some_and(|suffix| suffix.starts_with('/'))
            })
            .max_by_key(|(root, _)| root.len())
            .map(|(_, statistics)| statistics)
    }
}

/// Write `struct statfs` and return 0. The path must already be resolved and
/// the statistics must be configured for it.
pub(crate) fn publish(
    engine: &mut Engine,
    path: &str,
    buffer: u64,
    abi: super::Abi,
) -> Result<(), Error> {
    // fs/namei.c getname_flags: statfs does not pass LOOKUP_EMPTY, so an empty
    // path is ENOENT before any lookup happens.
    if path.is_empty() {
        return abi.failure(engine, 2);
    }
    let Some(statistics) = engine.filesystem_statistics_for(path).copied() else {
        return Err(Error::MissingFilesystemStatistics(path.to_owned()));
    };
    let end = buffer
        .checked_add(STATFS_SIZE as u64)
        .ok_or_else(|| Error::Allocation("statfs buffer overflow".into()))?;
    crate::libc_memory::access(engine, buffer, STATFS_SIZE as u64, true)?;
    if end < buffer {
        return Err(Error::Allocation("statfs buffer overflow".into()));
    }
    let mut bytes = [0_u8; STATFS_SIZE];
    let mut slot = 0_usize;
    let mut put = |value: u64| {
        bytes[slot * 8..slot * 8 + 8].copy_from_slice(&value.to_le_bytes());
        slot += 1;
    };
    put(statistics.magic);
    put(statistics.block_size);
    put(statistics.blocks);
    put(statistics.free_blocks);
    put(statistics.available_blocks);
    put(statistics.files);
    put(statistics.free_files);
    // f_fsid is two int32 values in one slot. This VM assigns no filesystem
    // identity, so the slot stays zero rather than carrying a made-up id.
    put(0);
    put(statistics.name_length);
    put(statistics.fragment_size);
    put(statistics.flags);
    // f_spare[4] stays zero.
    crate::libc_memory::write(engine, buffer, &bytes)?;
    engine.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn statistics() -> FilesystemStatistics {
        FilesystemStatistics {
            magic: 0xef53,
            block_size: 4096,
            blocks: 1_000_000,
            free_blocks: 500_000,
            available_blocks: 400_000,
            files: 64_000,
            free_files: 60_000,
            name_length: 255,
            fragment_size: 4096,
            flags: 0,
        }
    }

    fn invoke(engine: &mut Engine, path: &str) -> Result<u64, Error> {
        let text = engine.alloc_data(path.len() as u64 + 1, 1).unwrap();
        engine.write(text, path.as_bytes()).unwrap();
        engine.write_u32(text + path.len() as u64, 0).unwrap();
        let buffer = engine.alloc_data(STATFS_SIZE as u64, 8).unwrap();
        engine.uc.reg_write(RegisterARM64::X0, text).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, buffer).unwrap();
        super::super::dispatch(engine, 43, 0, super::super::Abi::Raw, 0)?;
        Ok(buffer)
    }

    #[test]
    fn a_configured_prefix_reports_its_exact_statistics() {
        let mut e = Engine::new().unwrap();
        e.configure_filesystem_statistics("/data", statistics())
            .unwrap();
        let buffer = invoke(&mut e, "/data/user/0/app").unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        let word = |slot: usize| {
            u64::from_le_bytes(
                e.read(buffer + slot as u64 * 8, 8)
                    .unwrap()
                    .try_into()
                    .unwrap(),
            )
        };
        assert_eq!(word(0), 0xef53);
        assert_eq!(word(1), 4096);
        assert_eq!(word(2), 1_000_000);
        assert_eq!(word(3), 500_000);
        assert_eq!(word(4), 400_000);
        assert_eq!(word(5), 64_000);
        assert_eq!(word(6), 60_000);
        // f_fsid stays zero: this VM assigns no filesystem identity.
        assert_eq!(word(7), 0);
        assert_eq!(word(8), 255);
        assert_eq!(word(9), 4096);
        assert_eq!(word(10), 0);
        for slot in 11..15 {
            assert_eq!(word(slot), 0, "spare slot {slot}");
        }
    }

    #[test]
    fn the_longest_configured_prefix_wins() {
        let mut e = Engine::new().unwrap();
        let mut outer = statistics();
        outer.block_size = 1024;
        let mut inner = statistics();
        inner.block_size = 8192;
        e.configure_filesystem_statistics("/data", outer).unwrap();
        e.configure_filesystem_statistics("/data/user", inner)
            .unwrap();
        let buffer = invoke(&mut e, "/data/user/0").unwrap();
        let bsize = u64::from_le_bytes(e.read(buffer + 8, 8).unwrap().try_into().unwrap());
        assert_eq!(bsize, 8192);
        // A path outside every prefix is not resolved to either entry.
        assert!(matches!(
            invoke(&mut e, "/system"),
            Err(Error::MissingFilesystemStatistics(_))
        ));
    }

    #[test]
    fn an_unconfigured_path_fails_instead_of_reporting_invented_capacity() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            invoke(&mut e, "/data"),
            Err(Error::MissingFilesystemStatistics(_))
        ));
        // A sibling prefix does not match.
        e.configure_filesystem_statistics("/data", statistics())
            .unwrap();
        assert!(matches!(
            invoke(&mut e, "/database"),
            Err(Error::MissingFilesystemStatistics(_))
        ));
    }

    #[test]
    fn an_empty_path_is_enoent_without_touching_the_buffer() {
        let mut e = Engine::new().unwrap();
        e.configure_filesystem_statistics("/data", statistics())
            .unwrap();
        let buffer = e.alloc_data(STATFS_SIZE as u64, 8).unwrap();
        e.write(buffer, &[0xff; STATFS_SIZE]).unwrap();
        let text = e.alloc_data(1, 1).unwrap();
        e.write(text, b"\0").unwrap();
        e.uc.reg_write(RegisterARM64::X0, text).unwrap();
        e.uc.reg_write(RegisterARM64::X1, buffer).unwrap();
        super::super::dispatch(&mut e, 43, 0, super::super::Abi::Raw, 0).unwrap();
        // Raw ABI returns -ENOENT and leaves the buffer untouched.
        assert_eq!(e.reg(0).unwrap(), u64::MAX - 1);
        assert_eq!(e.read(buffer, STATFS_SIZE).unwrap(), [0xff; STATFS_SIZE]);
    }

    #[test]
    fn a_relative_or_embedded_nul_root_is_rejected() {
        let mut e = Engine::new().unwrap();
        for path in ["data", "", "/data\0x"] {
            assert!(
                e.configure_filesystem_statistics(path, statistics())
                    .is_err(),
                "accepted {path:?}"
            );
        }
    }
}
