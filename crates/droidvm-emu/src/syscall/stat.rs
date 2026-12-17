//! Android 16 `newfstatat(2)` record output on LP64.
//!
//! `libc/include/sys/stat.h` declares the LP64 `struct stat` through
//! `__STAT64_BODY`, which arm64 shares with riscv64:
//!
//! ```text
//! st_dev, st_ino, st_mode (u32), st_nlink (u32), st_uid (u32), st_gid (u32),
//! st_rdev, __pad1, st_size, st_blksize (i32), __pad2 (i32), st_blocks,
//! st_atim { tv_sec, tv_nsec }, st_mtim { ... }, st_ctim { ... },
//! __unused4 (u32), __unused5 (u32)
//! ```
//!
//! The record is 128 bytes. Only attributes the VM can derive from a modeled
//! path are written; everything else stays zero rather than carrying an
//! invented identity. A path the VM does not model fails instead of
//! publishing an all-zero record.
use crate::{Engine, Error};

/// LP64 `struct stat` size in bytes.
const STAT_SIZE: usize = 128;

/// `include/uapi/asm-generic/stat.h`. File type mask and the kinds this
/// VM can distinguish.
const S_IFMT: u32 = 0xf000;
const S_IFDIR: u32 = 0x4000;
const S_IFREG: u32 = 0x8000;

const DIRECTORY_PERMISSIONS: u32 = droidvm_fs::Writable::DEFAULT_DIRECTORY_PERMISSIONS;

/// What the VM knows about one resolved path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    Directory { permissions: u32 },
    Character,
    Pipe,
    Link { size: u64 },
    Regular { size: u64, permissions: u32 },
}

impl Node {
    pub(super) const fn regular(size: u64) -> Self {
        Self::Regular {
            size,
            permissions: droidvm_fs::Writable::DEFAULT_FILE_PERMISSIONS,
        }
    }

    pub(crate) const DEFAULT_DIRECTORY: Self = Self::Directory {
        permissions: DIRECTORY_PERMISSIONS,
    };
}

/// Write `struct stat` for a resolved path and return 0.
///
/// `node` is `None` when the path does not exist, which reports `ENOENT`
/// without touching the output buffer, exactly as the kernel does.
pub(crate) fn publish(
    engine: &mut Engine,
    node: Option<Node>,
    buffer: u64,
    abi: super::Abi,
) -> Result<(), Error> {
    let Some(node) = node else {
        return abi.failure(engine, 2);
    };
    let end = buffer
        .checked_add(STAT_SIZE as u64)
        .ok_or_else(|| Error::Allocation("stat buffer overflow".into()))?;
    if end < buffer {
        return Err(Error::Allocation("stat buffer overflow".into()));
    }
    crate::libc_memory::access(engine, buffer, STAT_SIZE as u64, true)?;
    let mut bytes = [0_u8; STAT_SIZE];
    let (mode, size) = match node {
        Node::Character => (0o020_000, 0),
        Node::Pipe => (0o010_000, 0),
        Node::Link { size } => (0o120_777, size),
        Node::Directory { permissions } => (S_IFDIR | permissions, 0),
        Node::Regular { size, permissions } => (S_IFREG | permissions, size),
    };
    // st_mode occupies bytes 16..20 as a u32; the surrounding words stay zero.
    bytes[0x10..0x14].copy_from_slice(&mode.to_le_bytes());
    // st_size is an off_t at offset 0x30. A directory reports no bytes.
    bytes[0x30..0x38].copy_from_slice(&size.to_le_bytes());
    // st_blksize at 0x38: this VM models no block allocation, so the value is
    // the page size a regular file would be read in.
    if matches!(node, Node::Regular { .. }) {
        bytes[0x38..0x3c].copy_from_slice(&(crate::PAGE as u32).to_le_bytes());
    }
    // st_dev, st_ino, st_uid, st_gid, st_rdev, st_blocks and the three
    // timestamps stay zero. This VM assigns no device, inode or ownership
    // identity, and the guest's readers of this record ignore those fields.
    debug_assert_eq!(mode & !S_IFMT | (mode & S_IFMT), mode);
    crate::libc_memory::write(engine, buffer, &bytes)?;
    engine.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn invoke(engine: &mut Engine, node: Option<Node>) -> Result<u64, Error> {
        let buffer = engine.alloc_data(STAT_SIZE as u64, 8).unwrap();
        engine.write(buffer, &[0xff; STAT_SIZE]).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, buffer).unwrap();
        publish(engine, node, buffer, super::super::Abi::Raw)?;
        Ok(buffer)
    }

    fn word(engine: &Engine, buffer: u64, offset: u64) -> u64 {
        u64::from_le_bytes(engine.read(buffer + offset, 8).unwrap().try_into().unwrap())
    }

    #[test]
    fn new_directory_permissions_survive_repeated_creation_and_stat() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data").unwrap();
        let path = b"/data/databases";
        assert_eq!(crate::files::mkdir_path(&e, path, 0o771).unwrap(), Ok(()));
        assert_eq!(crate::files::mkdir_path(&e, path, 0o700).unwrap(), Err(17));
        let node = super::super::newfstatat::node(&e, path).unwrap();
        let buffer = invoke(&mut e, node).unwrap();
        assert_eq!(word(&e, buffer, 0x10), u64::from(S_IFDIR | 0o771));
    }

    #[test]
    fn a_directory_reports_its_type_without_an_invented_size() {
        let mut e = Engine::new().unwrap();
        let buffer = invoke(&mut e, Some(Node::DEFAULT_DIRECTORY)).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        let mode = u32::from_le_bytes(e.read(buffer + 0x10, 4).unwrap().try_into().unwrap());
        assert_eq!(mode & S_IFMT, S_IFDIR);
        assert_eq!(mode & 0o777, DIRECTORY_PERMISSIONS);
        // A directory reports no bytes and no block size.
        assert_eq!(word(&e, buffer, 0x30), 0);
        assert_eq!(word(&e, buffer, 0x38), 0);
    }

    #[test]
    fn stat_tracks_the_mode_of_the_named_file_and_the_original_open_inode() {
        let mut e = Engine::new().unwrap();
        let path = "/data/test";
        e.mount_writable(b"/data").unwrap();
        e.seed_writable_file(path, b"open").unwrap();
        let fd = crate::files::open_path(&mut e, path.as_bytes(), 0)
            .unwrap()
            .unwrap();
        let root = e.writable_root(path.as_bytes()).unwrap().clone();
        root.set_file_permissions(path.as_bytes(), 0o660).unwrap();
        let node = super::super::newfstatat::node(&e, path.as_bytes()).unwrap();
        let out = invoke(&mut e, node).unwrap();
        assert_eq!(word(&e, out, 0x10), u64::from(S_IFREG | 0o660));
        root.unlink(path.as_bytes()).unwrap();
        e.seed_writable_file(path, b"new").unwrap();
        for (name, size, mode) in [
            (path.to_string(), 3, 0o600),
            (format!("/proc/self/fd/{fd}"), 4, 0o660),
        ] {
            let node = super::super::newfstatat::node(&e, name.as_bytes()).unwrap();
            let out = invoke(&mut e, node).unwrap();
            assert_eq!(word(&e, out, 0x10), u64::from(S_IFREG | mode));
            assert_eq!(word(&e, out, 0x30), size);
        }
    }

    #[test]
    fn a_regular_file_reports_its_real_length() {
        let mut e = Engine::new().unwrap();
        let buffer = invoke(&mut e, Some(Node::regular(4097))).unwrap();
        let mode = u32::from_le_bytes(e.read(buffer + 0x10, 4).unwrap().try_into().unwrap());
        assert_eq!(mode & S_IFMT, S_IFREG);
        assert_eq!(word(&e, buffer, 0x30), 4097);
    }

    #[test]
    fn every_field_the_vm_cannot_derive_stays_zero() {
        let mut e = Engine::new().unwrap();
        let buffer = invoke(&mut e, Some(Node::regular(8))).unwrap();
        for offset in [
            0x00_u64, 0x08, 0x20, 0x28, 0x40, 0x48, 0x50, 0x58, 0x60, 0x68, 0x70,
        ] {
            assert_eq!(word(&e, buffer, offset), 0, "offset {offset:#x}");
        }
        // st_nlink, st_uid and st_gid share the word after st_mode.
        assert_eq!(word(&e, buffer, 0x14), 0);
    }

    #[test]
    fn an_absent_path_is_enoent_without_touching_the_buffer() {
        let mut e = Engine::new().unwrap();
        let buffer = invoke(&mut e, None).unwrap();
        assert_eq!(e.reg(0).unwrap(), u64::MAX - 1);
        assert_eq!(e.read(buffer, STAT_SIZE).unwrap(), [0xff; STAT_SIZE]);
    }

    #[test]
    fn an_unwritable_buffer_fails_before_any_record_is_built() {
        let mut e = Engine::new().unwrap();
        let buffer = e.alloc_data(STAT_SIZE as u64, 8).unwrap();
        e.uc.mem_protect(
            buffer,
            crate::PAGE,
            unicorn_engine::unicorn_const::Prot::READ,
        )
        .unwrap();
        assert!(publish(
            &mut e,
            Some(Node::DEFAULT_DIRECTORY),
            buffer,
            super::super::Abi::Raw
        )
        .is_err());
    }
}
