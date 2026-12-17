//! 虚拟文件系统与 Android 属性系统。

mod mounts;
pub use mounts::{FileSource, Mounted, Mounts};
mod writable;
pub use writable::{Writable, MAX_WRITABLE_FILE, MAX_WRITABLE_TOTAL};

use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    Arc,
};

const APPEND: u32 = 0x400;
const NONBLOCK: u32 = 0x800;
const LARGEFILE: u32 = 0x2_0000;
const CLOEXEC: u32 = 0x8_0000;
// Guest AArch64 O_NOFOLLOW is 0x8000. O_CREAT and O_TRUNC only reach a
// writable root; read-only opens still reject them.
const CREAT: u32 = 0x40;
const TRUNC: u32 = 0x200;
const OPEN_FLAGS: u32 = APPEND | NONBLOCK | 0x8000 | LARGEFILE | CLOEXEC;
// A writable open additionally accepts O_CREAT and O_TRUNC.
const WRITABLE_FLAGS: u32 = OPEN_FLAGS | CREAT | TRUNC;

/// crate 版本。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A descriptor's modeled open-file target. Other VFS nodes are not implemented yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Memory-fed standard input or captured standard output/error (0, 1, 2).
    Standard(u8),
    /// Operating-system entropy device.
    Urandom,
    /// EOF on reads, discards writes without consuming guest memory.
    Null,
    /// Live guest descriptor directory.
    ProcSelfFd,
    /// Immutable bytes with a cursor private to the open file.
    Snapshot,
    /// Read-only regular file backed by injected immutable bytes.
    Regular,
    /// A guest-writable file whose bytes live in an explicit writable root.
    Writable,
}
/// An open descriptor. Flags use the guest Linux fcntl ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Descriptor {
    pub target: Target,
    pub flags: u32,
}
impl Descriptor {
    pub fn readable(self) -> bool {
        self.flags & 3 != 1
    }
    pub fn writable(self) -> bool {
        self.flags & 3 != 0
    }
}
/// Explicit failures when creating a modeled descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    UnsupportedFlags(u32),
    Limit,
    Memory,
    /// A guest errno reported by the writable store.
    Errno(u32),
}

impl OpenError {
    /// Map a writable-store errno into the descriptor error the caller maps
    /// back to a guest errno.
    pub fn from_errno(errno: u32) -> Self {
        Self::Errno(errno)
    }
}
enum Contents {
    Snapshot(Vec<u8>),
    Regular(Arc<[u8]>),
}

// A fresh description retains the file identity selected at open time.
// Duplicates share the description and cursor, independent opens only the data.
struct WritableFile {
    file: writable::Handle,
    cursor: AtomicU64,
}

// Each open owns a new description. Duplicates share its immutable bytes and
// logical position. Only &mut Descriptors can change the cursor, so relaxed
// access suffices while allowing the table to remain Send + Sync.
struct ReadOnlyFile {
    path: Option<Vec<u8>>,
    contents: Contents,
    cursor: AtomicU64,
}

impl ReadOnlyFile {
    fn at(&self, offset: u64) -> &[u8] {
        let bytes: &[u8] = match &self.contents {
            Contents::Snapshot(bytes) => bytes,
            Contents::Regular(bytes) => bytes,
        };
        let start = offset.min(bytes.len() as u64) as usize;
        &bytes[start..]
    }
}

enum Node {
    FdDirectory(AtomicU64),
    Device(Target),
    File(ReadOnlyFile),
    Writable(WritableFile),
}

// Like the cursor, status flags are mutated only through &mut Descriptors.
struct OpenFile {
    node: Node,
    flags: AtomicU32,
}

struct Entry {
    owner_tag: u64,
    file: Arc<OpenFile>,
    cloexec: bool,
}

impl Entry {
    fn new(node: Node, flags: u32) -> Self {
        Self {
            owner_tag: 0,
            file: Arc::new(OpenFile {
                node,
                flags: AtomicU32::new(flags & !CLOEXEC),
            }),
            cloexec: flags & CLOEXEC != 0,
        }
    }

    fn duplicate(&self, cloexec: bool) -> Self {
        Self {
            owner_tag: 0,
            file: Arc::clone(&self.file),
            cloexec,
        }
    }
}

/// Per-process descriptor namespace shared with the three standard streams.
pub struct Descriptors {
    entries: Vec<Option<Entry>>,
    limit: usize,
}

impl std::fmt::Debug for Descriptors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A diagnostic must not dump open file contents.
        f.debug_struct("Descriptors")
            .field("open", &self.entries.iter().flatten().count())
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}
impl Default for Descriptors {
    fn default() -> Self {
        Self::new(1024)
    }
}
impl Descriptors {
    /// Configure the VM descriptor resource limit (not a claim about a device's RLIMIT).
    pub fn new(limit: usize) -> Self {
        assert!(limit >= 3 && i32::try_from(limit).is_ok());
        Self {
            entries: (0..3)
                .map(|index| {
                    Some(Entry::new(
                        Node::Device(Target::Standard(index)),
                        u32::from(index != 0),
                    ))
                })
                .collect(),
            limit,
        }
    }
    fn entry(&self, fd: i32) -> Option<&Entry> {
        self.entries.get(usize::try_from(fd).ok()?)?.as_ref()
    }

    pub fn get(&self, fd: i32) -> Option<Descriptor> {
        let entry = self.entry(fd)?;
        let target = match &entry.file.node {
            Node::Device(target) => *target,
            Node::FdDirectory(_) => Target::ProcSelfFd,
            Node::File(file) => match &file.contents {
                Contents::Snapshot(_) => Target::Snapshot,
                Contents::Regular(_) => Target::Regular,
            },
            Node::Writable(_) => Target::Writable,
        };
        let flags =
            entry.file.flags.load(Ordering::Relaxed) | if entry.cloexec { CLOEXEC } else { 0 };
        Some(Descriptor { target, flags })
    }

    /// Guest `F_GETFL`. Arm64 open forces `O_LARGEFILE` on newly opened files.
    pub fn status_flags(&self, fd: i32) -> Option<u32> {
        let file = &self.entry(fd)?.file;
        let flags = file.flags.load(Ordering::Relaxed);
        Some(match file.node {
            Node::Device(Target::Standard(_)) => flags & (3 | APPEND | NONBLOCK),
            _ => flags | LARGEFILE,
        })
    }

    /// Replace both mutable status bits for all aliases in one store.
    pub fn set_status(&mut self, fd: i32, append: bool, nonblocking: bool) -> bool {
        let Some(entry) = self.entry(fd) else {
            return false;
        };
        let flags = &entry.file.flags;
        let mut updated = flags.load(Ordering::Relaxed) & !(APPEND | NONBLOCK);
        if append {
            updated |= APPEND;
        }
        if nonblocking {
            updated |= NONBLOCK;
        }
        flags.store(updated, Ordering::Relaxed);
        true
    }

    /// Change `O_NONBLOCK` for every alias of this open file description.
    pub fn set_nonblocking(&mut self, fd: i32, enabled: bool) -> bool {
        let Some(entry) = self.entry(fd) else {
            return false;
        };
        let flags = &entry.file.flags;
        if enabled {
            flags.fetch_or(NONBLOCK, Ordering::Relaxed);
        } else {
            flags.fetch_and(!NONBLOCK, Ordering::Relaxed);
        }
        true
    }

    /// Compare open file descriptions, independent of descriptor flags.
    /// Separate opens of the same target have distinct identities.
    pub fn same_open_file(&self, first: i32, second: i32) -> Option<bool> {
        Some(Arc::ptr_eq(
            &self.entry(first)?.file,
            &self.entry(second)?.file,
        ))
    }

    /// Exclusive upper bound of the descriptor namespace.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Change only this descriptor's close-on-exec bit.
    pub fn set_cloexec(&mut self, fd: i32, enabled: bool) -> bool {
        let Some(Some(entry)) = self.entries.get_mut(fd as usize) else {
            return false;
        };
        entry.cloexec = enabled;
        true
    }

    /// Duplicate into the lowest available slot. Invalid sources return `Ok(None)`.
    pub fn duplicate(&mut self, fd: i32) -> Result<Option<i32>, OpenError> {
        self.duplicate_from(fd, 0, false)
    }

    /// Choose the lowest free descriptor at or above minimum.
    /// Invalid sources return `Ok(None)`; an empty or full range returns `Limit`.
    pub fn duplicate_from(
        &mut self,
        source: i32,
        minimum: u32,
        cloexec: bool,
    ) -> Result<Option<i32>, OpenError> {
        let Some(entry) = self.entry(source) else {
            return Ok(None);
        };
        self.insert_from(entry.duplicate(cloexec), minimum as usize)
            .map(Some)
    }

    /// Replace a specific slot. Invalid descriptors return `Ok(None)`.
    /// A valid self-duplication preserves all flags, as in dup2.
    pub fn duplicate_to(
        &mut self,
        source: i32,
        target: i32,
        cloexec: bool,
    ) -> Result<Option<i32>, OpenError> {
        let Some(entry) = self.entry(source) else {
            return Ok(None);
        };
        if source == target {
            return Ok(Some(target));
        }
        let index = target as usize;
        if index >= self.limit {
            return Ok(None);
        }
        self.replace(index, entry.duplicate(cloexec)).map(Some)
    }

    fn replace(&mut self, index: usize, copy: Entry) -> Result<i32, OpenError> {
        if index >= self.entries.len() {
            self.entries
                .try_reserve(index + 1 - self.entries.len())
                .map_err(|_| OpenError::Memory)?;
            self.entries.resize_with(index + 1, || None);
        }
        self.entries[index] = Some(copy);
        Ok(index as i32)
    }

    // Android 16 bionic/libc/bionic/fdsan.cpp:245–257,299–310.
    /// Compare and exchange a guest fdsan owner tag. A tag belongs to a
    /// descriptor slot, never to its shared open file description. Closed or
    /// replaced slots cannot be reclaimed with the previous owner's tag.
    pub fn exchange_owner_tag(&mut self, fd: i32, expected: u64, replacement: u64) -> bool {
        let Some(Some(entry)) = self.entries.get_mut(fd as usize) else {
            return false;
        };
        if entry.owner_tag != expected {
            return false;
        }
        entry.owner_tag = replacement;
        true
    }

    pub fn close(&mut self, fd: i32) -> bool {
        usize::try_from(fd)
            .ok()
            .and_then(|i| self.entries.get_mut(i))
            .and_then(Option::take)
            .is_some()
    }
    /// Open the modeled random device with the requested access and flags.
    pub fn open_urandom(&mut self, flags: u32) -> Result<i32, OpenError> {
        self.open_device(Target::Urandom, flags)
    }

    /// Open the guest null device without opening a file on the host.
    pub fn open_null(&mut self, flags: u32) -> Result<i32, OpenError> {
        self.open_device(Target::Null, flags)
    }

    /// Names in /proc/self/fd, in guest slot order.
    pub fn fd_names(&self) -> impl Iterator<Item = String> + '_ {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(fd, entry)| entry.as_ref().map(|_| fd.to_string()))
    }

    pub fn open_fd_directory(&mut self, flags: u32) -> Result<i32, OpenError> {
        const DIRECTORY: u32 = 0x4000;
        if flags & (3 | TRUNC | CREAT) != 0 {
            return Err(OpenError::Errno(21));
        }
        if flags & !(OPEN_FLAGS | DIRECTORY) != 0 {
            return Err(OpenError::UnsupportedFlags(flags));
        }
        self.insert(Entry::new(Node::FdDirectory(AtomicU64::new(0)), flags))
    }

    /// Next slot to enumerate, shared across duplicates of this open directory.
    pub fn directory_position(&self, fd: i32) -> Option<u64> {
        let Node::FdDirectory(cursor) = &self.entry(fd)?.file.node else {
            return None;
        };
        Some(cursor.load(Ordering::Relaxed))
    }

    pub fn set_directory_position(&mut self, fd: i32, position: u64) -> bool {
        let Some(Node::FdDirectory(cursor)) = self.entry(fd).map(|entry| &entry.file.node) else {
            return false;
        };
        if position > i64::MAX as u64 {
            return false;
        }
        cursor.store(position, Ordering::Relaxed);
        true
    }

    fn open_device(&mut self, target: Target, flags: u32) -> Result<i32, OpenError> {
        if flags & !(3 | OPEN_FLAGS) != 0 || flags & 3 == 3 {
            return Err(OpenError::UnsupportedFlags(flags));
        }
        self.insert(Entry::new(Node::Device(target), flags))
    }

    /// Open a read-only view. The last close drops its bytes and position.
    pub fn open_snapshot(&mut self, flags: u32, bytes: Vec<u8>) -> Result<i32, OpenError> {
        self.open_read_only(flags, Contents::Snapshot(bytes), None)
    }

    /// Open shared regular-file bytes with a new cursor, without host file access.
    pub fn open_regular(&mut self, flags: u32, bytes: Arc<[u8]>) -> Result<i32, OpenError> {
        self.open_read_only(flags, Contents::Regular(bytes), None)
    }

    pub fn open_named_snapshot(
        &mut self,
        flags: u32,
        bytes: Vec<u8>,
        path: &[u8],
    ) -> Result<i32, OpenError> {
        self.open_read_only(flags, Contents::Snapshot(bytes), Some(path.to_vec()))
    }
    pub fn open_named_regular(
        &mut self,
        flags: u32,
        bytes: Arc<[u8]>,
        path: &[u8],
    ) -> Result<i32, OpenError> {
        self.open_read_only(flags, Contents::Regular(bytes), Some(path.to_vec()))
    }
    /// Resolve a guest descriptor path, including writable files that moved
    /// or were unlinked after the open. Linux marks unlinked names as deleted.
    pub fn link_target_owned(&self, fd: i32) -> Option<Vec<u8>> {
        if let Some(file) = self.writable(fd) {
            return file.file.path();
        }
        self.link_target(fd).map(<[u8]>::to_vec)
    }

    /// Borrow stable paths only. Use `link_target_owned` after a rename or unlink.
    pub fn link_target(&self, fd: i32) -> Option<&[u8]> {
        match &self.entry(fd)?.file.node {
            Node::File(file) => file.path.as_deref(),
            Node::Writable(file) => file.file.original_path(),
            Node::FdDirectory(_) => Some(b"/proc/self/fd"),
            Node::Device(Target::Null) => Some(b"/dev/null"),
            Node::Device(Target::Urandom) => Some(b"/dev/urandom"),
            // Virtual pipe IDs belong to the original streams, including aliases.
            Node::Device(Target::Standard(0)) => Some(b"pipe:[1]"),
            Node::Device(Target::Standard(1)) => Some(b"pipe:[2]"),
            Node::Device(Target::Standard(2)) => Some(b"pipe:[3]"),
            Node::Device(_) => None,
        }
    }

    fn open_read_only(
        &mut self,
        flags: u32,
        contents: Contents,
        path: Option<Vec<u8>>,
    ) -> Result<i32, OpenError> {
        if flags & !OPEN_FLAGS != 0 {
            return Err(OpenError::UnsupportedFlags(flags));
        }
        self.insert(Entry::new(
            Node::File(ReadOnlyFile {
                path,
                contents,
                cursor: AtomicU64::new(0),
            }),
            flags,
        ))
    }

    /// Retain immutable backing independently of descriptor lifetime and cursor.
    pub fn regular_bytes(&self, fd: i32) -> Option<Arc<[u8]>> {
        match &self.snapshot(fd)?.contents {
            Contents::Regular(bytes) => Some(Arc::clone(bytes)),
            Contents::Snapshot(_) => None,
        }
    }

    fn snapshot(&self, fd: i32) -> Option<&ReadOnlyFile> {
        match &self.entry(fd)?.file.node {
            Node::File(file) => Some(file),
            Node::Device(_) | Node::FdDirectory(_) | Node::Writable(_) => None,
        }
    }

    fn writable(&self, fd: i32) -> Option<&WritableFile> {
        match &self.entry(fd)?.file.node {
            Node::Writable(file) => Some(file),
            Node::Device(_) | Node::FdDirectory(_) | Node::File(_) => None,
        }
    }

    /// Open an existing guest-writable file with a private cursor. The path
    /// lookup is authoritative even if the caller's earlier snapshot predates
    /// a truncation. Keep the snapshot parameter for existing callers.
    pub fn open_writable(
        &mut self,
        flags: u32,
        _bytes: Vec<u8>,
        root: crate::Writable,
        path: Vec<u8>,
    ) -> Result<i32, OpenError> {
        // The two access-mode bits are part of every open; O_RDWR is valid
        // here because a writable file can be both read and written.
        if flags & !(3 | WRITABLE_FLAGS) != 0 || flags & 3 == 3 {
            return Err(OpenError::UnsupportedFlags(flags));
        }
        self.insert(Entry::new(
            Node::Writable(WritableFile {
                file: writable::Handle::open(root, path).map_err(OpenError::from_errno)?,
                cursor: AtomicU64::new(0),
            }),
            flags,
        ))
    }

    /// Copy the bytes of a writable file at an absolute offset.
    pub fn writable_at(&self, fd: i32, offset: u64) -> Option<Vec<u8>> {
        self.writable(fd)?.file.read(offset)
    }

    /// Current length of a writable file.
    pub fn writable_length(&self, fd: i32) -> Option<usize> {
        self.writable_metadata(fd).map(|(length, _)| length)
    }

    /// Size and permission bits of an open writable inode, even after unlink.
    pub fn writable_metadata(&self, fd: i32) -> Option<(usize, u32)> {
        self.writable(fd)?.file.metadata()
    }

    /// Commit a write at an absolute offset and return the bytes written.
    pub fn writable_write_at(&mut self, fd: i32, offset: usize, data: &[u8]) -> Result<usize, u32> {
        let Some(file) = self.writable(fd) else {
            return Err(9);
        };
        file.file.write(offset, data)?;
        Ok(data.len())
    }

    /// Signed file offset of a writable file, never negative.
    pub fn writable_position(&self, fd: i32) -> Option<u64> {
        Some(self.writable(fd)?.cursor.load(Ordering::Relaxed))
    }

    /// Commit an absolute position. Seeking does not extend the file.
    pub fn set_writable_position(&mut self, fd: i32, position: u64) -> bool {
        let Some(file) = self.writable(fd) else {
            return false;
        };
        if i64::try_from(position).is_err() {
            return false;
        }
        file.cursor.store(position, Ordering::Relaxed);
        true
    }

    /// Advance the shared position by the bytes actually transferred.
    pub fn advance_writable(&mut self, fd: i32, count: usize) -> bool {
        let Some(file) = self.writable(fd) else {
            return false;
        };
        let cursor = file.cursor.load(Ordering::Relaxed);
        if cursor
            .checked_add(count as u64)
            .is_none_or(|next| i64::try_from(next).is_err())
        {
            return false;
        }
        file.cursor.store(cursor + count as u64, Ordering::Relaxed);
        true
    }

    /// Set a writable file's length, zero-filling an extension.
    pub fn writable_truncate(&mut self, fd: i32, length: usize) -> Result<(), u32> {
        let Some(file) = self.writable(fd) else {
            return Err(9);
        };
        file.file.truncate(length)
    }

    /// Borrow bytes at an absolute offset without changing the shared position.
    pub fn snapshot_at(&self, fd: i32, offset: u64) -> Option<&[u8]> {
        Some(self.snapshot(fd)?.at(offset))
    }

    /// Read the signed file offset as a non-negative value, even past EOF.
    pub fn snapshot_position(&self, fd: i32) -> Option<u64> {
        Some(self.snapshot(fd)?.cursor.load(Ordering::Relaxed))
    }

    /// Commit a representable absolute file position. Seeking does not extend the file.
    pub fn set_snapshot_position(&mut self, fd: i32, position: u64) -> bool {
        let Some(file) = self.snapshot(fd) else {
            return false;
        };
        if i64::try_from(position).is_err() {
            return false;
        }
        file.cursor.store(position, Ordering::Relaxed);
        true
    }

    /// Borrow the unread suffix, including an empty slice at or past EOF.
    pub fn snapshot_remaining(&self, fd: i32) -> Option<&[u8]> {
        let file = self.snapshot(fd)?;
        Some(file.at(file.cursor.load(Ordering::Relaxed)))
    }

    /// Commit only the bytes copied successfully into the guest buffer.
    pub fn advance_snapshot(&mut self, fd: i32, count: usize) -> bool {
        let Some(file) = self.snapshot(fd) else {
            return false;
        };
        let cursor = file.cursor.load(Ordering::Relaxed);
        if count > file.at(cursor).len() {
            return false;
        }
        file.cursor.store(cursor + count as u64, Ordering::Relaxed);
        true
    }

    fn insert(&mut self, entry: Entry) -> Result<i32, OpenError> {
        self.insert_from(entry, 0)
    }

    fn insert_from(&mut self, entry: Entry, minimum: usize) -> Result<i32, OpenError> {
        let index = (minimum..self.entries.len())
            .find(|&i| self.entries[i].is_none())
            .unwrap_or_else(|| minimum.max(self.entries.len()));
        if index >= self.limit {
            return Err(OpenError::Limit);
        }
        self.replace(index, entry)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_owners_do_not_follow_duplicates_or_reuse() {
        let mut fds = Descriptors::default();
        let fd = fds.open_snapshot(0, vec![1]).unwrap();
        assert!(fds.exchange_owner_tag(fd, 0, 41));
        let copy = fds.duplicate(fd).unwrap().unwrap();
        assert!(fds.exchange_owner_tag(copy, 0, 42));
        assert!(!fds.exchange_owner_tag(fd, 42, 0));
        assert!(fds.exchange_owner_tag(fd, 41, 41));
        assert!(fds.close(fd));
        assert!(!fds.exchange_owner_tag(fd, 41, 0));
        assert_eq!(fds.open_snapshot(0, vec![2]).unwrap(), fd);
        assert!(!fds.exchange_owner_tag(fd, 41, 0));
        assert!(fds.exchange_owner_tag(fd, 0, 43));
        assert_eq!(fds.duplicate_to(copy, fd, false).unwrap(), Some(fd));
        assert!(fds.exchange_owner_tag(fd, 0, 44));
        assert!(fds.exchange_owner_tag(copy, 42, 0));
    }

    #[test]
    fn descriptors_use_the_lowest_free_slot_including_closed_standard_streams() {
        let mut descriptors = Descriptors::new(8);
        assert_eq!(descriptors.open_urandom(0), Ok(3));
        assert_eq!(descriptors.open_urandom(2), Ok(4));
        assert!(descriptors.close(0));
        assert_eq!(descriptors.open_urandom(0x8_0000), Ok(0));
        assert_eq!(descriptors.get(0).unwrap().target, Target::Urandom);
        assert_eq!(descriptors.get(0).unwrap().flags, 0x8_0000);
        assert!(descriptors.close(3));
        assert!(!descriptors.close(3));
        assert_eq!(descriptors.open_urandom(0), Ok(3));
        assert!(descriptors.get(-1).is_none());
        assert!(!descriptors.close(-1));
    }
    #[test]
    fn limits_and_unknown_flags_do_not_publish_a_descriptor() {
        let mut descriptors = Descriptors::new(4);
        assert_eq!(
            descriptors.open_urandom(0x100),
            Err(OpenError::UnsupportedFlags(0x100))
        );
        assert_eq!(
            descriptors.open_urandom(3),
            Err(OpenError::UnsupportedFlags(3))
        );
        assert_eq!(descriptors.open_urandom(0x800), Ok(3));
        assert_eq!(descriptors.open_urandom(0), Err(OpenError::Limit));
        assert!(descriptors.close(1));
        assert_eq!(descriptors.open_urandom(0), Ok(1));
    }
    #[test]
    fn access_modes_follow_readonly_writeonly_and_readwrite_flags() {
        let mut descriptors = Descriptors::default();
        for (flags, read, write) in [(0, true, false), (1, false, true), (2, true, true)] {
            let fd = descriptors.open_urandom(flags).unwrap();
            let entry = descriptors.get(fd).unwrap();
            assert_eq!(entry.readable(), read);
            assert_eq!(entry.writable(), write);
        }
        assert!(descriptors.get(0).unwrap().readable());
        assert!(descriptors.get(1).unwrap().writable());
    }

    #[test]
    fn snapshots_advance_independently_and_invalid_counts_do_not_move_the_cursor() {
        let mut table = Descriptors::default();
        let a = table.open_snapshot(0, b"abc".to_vec()).unwrap();
        let b = table.open_snapshot(0, b"xyz".to_vec()).unwrap();
        assert!(table.advance_snapshot(a, 1));
        assert!(!table.advance_snapshot(a, 3));
        assert!(!table.advance_snapshot(a, usize::MAX));
        assert_eq!(table.snapshot_remaining(a), Some(&b"bc"[..]));
        assert_eq!(table.snapshot_remaining(b), Some(&b"xyz"[..]));
        assert!(table.advance_snapshot(a, 2));
        assert_eq!(table.snapshot_remaining(a), Some(&b""[..]));
        assert!(table.advance_snapshot(a, 0));
        assert!(!table.advance_snapshot(a, 1));
    }

    #[test]
    fn regular_opens_share_bytes_but_only_duplicates_share_the_cursor() {
        let mut table = Descriptors::default();
        let bytes: Arc<[u8]> = Arc::from(&b"abcd"[..]);
        let first = table.open_regular(CLOEXEC, Arc::clone(&bytes)).unwrap();
        let second = table.open_regular(0, Arc::clone(&bytes)).unwrap();
        let copy = table.duplicate(first).unwrap().unwrap();
        assert_eq!(table.same_open_file(first, second), Some(false));
        assert_eq!(table.same_open_file(first, copy), Some(true));
        for fd in [first, second, copy] {
            assert_eq!(table.get(fd).unwrap().target, Target::Regular);
            assert_eq!(table.snapshot_at(fd, 0).unwrap().as_ptr(), bytes.as_ptr());
        }
        assert_eq!(table.get(first).unwrap().flags, CLOEXEC);
        assert_eq!(table.get(copy).unwrap().flags, 0);
        assert!(table.advance_snapshot(copy, 2));
        assert_eq!(table.snapshot_remaining(first), Some(&b"cd"[..]));
        assert_eq!(table.snapshot_at(first, 1), Some(&b"bcd"[..]));
        assert_eq!(table.snapshot_position(copy), Some(2));
        assert_eq!(table.snapshot_position(second), Some(0));
        assert!(table.set_snapshot_position(first, 10));
        assert_eq!(table.snapshot_remaining(copy), Some(&b""[..]));
        assert!(!table.advance_snapshot(copy, 1));
        assert_eq!(table.snapshot_position(first), Some(10));
        assert_eq!(table.snapshot_remaining(second), Some(&b"abcd"[..]));
        assert!(table.close(first));
        assert!(table.close(second));
        drop(bytes);
        assert!(table.set_snapshot_position(copy, 3));
        assert_eq!(table.snapshot_remaining(copy), Some(&b"d"[..]));
    }

    #[test]
    fn regular_opens_require_read_only_flags_and_a_free_slot() {
        let mut table = Descriptors::new(4);
        let empty: Arc<[u8]> = Arc::from([]);
        for flags in [1, 2, 3, 0x40, 0x200, u32::MAX] {
            assert_eq!(
                table.open_regular(flags, Arc::clone(&empty)),
                Err(OpenError::UnsupportedFlags(flags))
            );
        }
        assert_eq!(table.open_regular(NONBLOCK, Arc::clone(&empty)), Ok(3));
        let entry = table.get(3).unwrap();
        assert!(entry.readable());
        assert!(!entry.writable());
        assert_eq!(table.status_flags(3), Some(NONBLOCK | LARGEFILE));
        assert_eq!(table.snapshot_remaining(3), Some(&b""[..]));
        assert_eq!(table.open_regular(0, empty), Err(OpenError::Limit));
        assert!(table.close(3));
        assert_eq!(table.open_snapshot(0, vec![1]), Ok(3));
        assert_eq!(table.get(3).unwrap().target, Target::Snapshot);
    }

    #[test]
    fn close_and_reuse_drop_snapshot_state_including_standard_slots() {
        let mut table = Descriptors::new(3);
        assert_eq!(table.open_snapshot(0, vec![]), Err(OpenError::Limit));
        assert!(table.close(1));
        assert_eq!(table.open_snapshot(0, vec![9, 8]), Ok(1));
        assert!(table.advance_snapshot(1, 1));
        assert!(table.close(1));
        assert_eq!(table.open_urandom(0), Ok(1));
        for fd in [-1, 0, 1, 2, 3, i32::MAX] {
            assert_eq!(table.snapshot_remaining(fd), None);
            assert!(!table.advance_snapshot(fd, 0));
        }
        assert!(table.close(1));
        assert_eq!(table.open_snapshot(0, vec![]), Ok(1));
        assert_eq!(table.snapshot_remaining(1), Some(&b""[..]));
        assert!(table.close(1));
        assert_eq!(table.snapshot_remaining(1), None);
    }

    #[test]
    fn snapshot_access_is_read_only_and_rejected_flags_leave_slots_free() {
        let mut table = Descriptors::new(4);
        for flags in [1, 2, 3, 0x40, 0x200, 0x4000, 0x20_0000, u32::MAX] {
            assert_eq!(
                table.open_snapshot(flags, vec![]),
                Err(OpenError::UnsupportedFlags(flags))
            );
        }
        let flags = 0x800 | 0x8000 | 0x2_0000 | 0x8_0000;
        assert_eq!(table.open_snapshot(flags, vec![1]), Ok(3));
        let entry = table.get(3).unwrap();
        assert_eq!(entry.target, Target::Snapshot);
        assert_eq!(entry.flags, flags);
        assert!(entry.readable());
        assert!(!entry.writable());
        assert_eq!(table.open_urandom(0), Err(OpenError::Limit));
    }

    #[test]
    fn duplicates_share_snapshot_and_cursor_across_close_and_slot_reuse() {
        let mut table = Descriptors::default();
        let original = table.open_snapshot(0x8_0800, b"abc".to_vec()).unwrap();
        assert!(table.advance_snapshot(original, 1));
        assert!(table.close(0));
        assert_eq!(table.duplicate(original), Ok(Some(0)));
        assert_eq!(table.get(0).unwrap().flags, 0x800);
        assert_eq!(table.get(original).unwrap().flags, 0x8_0800);
        assert!(std::ptr::eq(
            table.snapshot(0).unwrap(),
            table.snapshot(original).unwrap()
        ));
        assert_eq!(table.snapshot_remaining(0), Some(&b"bc"[..]));
        assert!(table.advance_snapshot(0, 1));
        assert_eq!(table.snapshot_position(original), Some(2));
        assert!(table.set_snapshot_position(original, 1));
        assert_eq!(table.snapshot_position(0), Some(1));
        assert!(table.close(original));
        assert_eq!(table.open_snapshot(0, b"new".to_vec()), Ok(original));
        assert_eq!(table.snapshot_position(original), Some(0));
        assert_eq!(table.snapshot_remaining(0), Some(&b"bc"[..]));
        assert!(table.close(0));
        assert_eq!(table.snapshot_remaining(original), Some(&b"new"[..]));
    }

    #[test]
    fn duplicate_to_grows_with_holes_and_shares_position_but_not_cloexec() {
        let mut table = Descriptors::new(7);
        let source = table.open_snapshot(0x800, b"abc".to_vec()).unwrap();
        assert_eq!(table.duplicate_to(source, 6, true), Ok(Some(6)));
        assert_eq!(table.get(6).unwrap().flags, CLOEXEC | 0x800);
        assert_eq!(table.get(source).unwrap().flags, 0x800);
        assert!(table.advance_snapshot(6, 1));
        assert_eq!(table.snapshot_remaining(source), Some(&b"bc"[..]));
        assert_eq!(table.get(5), None);
        assert_eq!(table.duplicate(6), Ok(Some(4)));
        assert_eq!(table.get(4), table.get(source));
        assert_eq!(table.open_urandom(2), Ok(5));
        assert_eq!(table.duplicate_to(5, 6, true), Ok(Some(6)));
        assert_eq!(table.get(6).unwrap().flags, CLOEXEC | 2);
        assert_eq!(table.get(6).unwrap().target, Target::Urandom);
        assert_eq!(table.snapshot_remaining(4), Some(&b"bc"[..]));
        assert_eq!(table.duplicate_to(6, 0, false), Ok(Some(0)));
        assert_eq!(table.get(0), table.get(5));
    }

    #[test]
    fn duplicate_to_validates_before_replacement_and_preserves_self() {
        let mut table = Descriptors::new(6);
        let fd = table.open_snapshot(CLOEXEC, b"abc".to_vec()).unwrap();
        assert!(table.advance_snapshot(fd, 1));
        assert_eq!(table.duplicate_to(fd, fd, false), Ok(Some(fd)));
        assert_eq!(table.get(fd).unwrap().flags, CLOEXEC);
        for bad in [-1, 4, 6, i32::MAX] {
            assert_eq!(table.duplicate_to(bad, fd, false), Ok(None));
            assert_eq!(table.duplicate_to(bad, bad, true), Ok(None));
        }
        for bad in [-1, 6, i32::MAX] {
            assert_eq!(table.duplicate_to(fd, bad, false), Ok(None));
        }
        assert_eq!(table.entries.len(), 4);
        assert_eq!(table.snapshot_remaining(fd), Some(&b"bc"[..]));
        assert_eq!(table.get(fd).unwrap().flags, CLOEXEC);
    }

    #[test]
    fn nonblocking_is_shared_by_aliases_while_cloexec_is_local() {
        let mut table = Descriptors::default();
        let original = table.open_null(CLOEXEC | 0x8000 | 2).unwrap();
        let independent = table.open_null(2).unwrap();
        let copy = table.duplicate(original).unwrap().unwrap();
        assert!(table.set_nonblocking(copy, true));
        assert_eq!(table.get(original).unwrap().flags, 0x8_8802);
        assert_eq!(table.get(copy).unwrap().flags, 0x8802);
        assert_eq!(table.status_flags(copy), Some(0x2_8802));
        assert_eq!(table.status_flags(original), table.status_flags(copy));
        assert_eq!(table.status_flags(independent), Some(0x2_0002));
        assert!(table.set_nonblocking(original, false));
        assert_eq!(table.get(copy).unwrap().flags, 0x8002);
        assert!(table.close(original));
        assert!(!table.set_nonblocking(original, true));
        assert_eq!(table.status_flags(original), None);
        assert_eq!(table.status_flags(-1), None);
    }

    #[test]
    fn status_replacement_preserves_access_and_private_flags_on_readonly_aliases() {
        let mut table = Descriptors::default();
        let fd = table
            .open_snapshot(CLOEXEC | APPEND | 0x8000, vec![1])
            .unwrap();
        let copy = table.duplicate(fd).unwrap().unwrap();
        assert_eq!(table.status_flags(copy), Some(0x2_8400));
        assert!(table.set_status(copy, false, true));
        assert_eq!(table.get(fd).unwrap().flags, CLOEXEC | 0x8800);
        assert!(table.set_status(fd, true, true));
        assert_eq!(table.status_flags(copy), Some(0x2_8c00));
        assert!(!table.get(copy).unwrap().writable());
        assert!(table.set_nonblocking(copy, false));
        assert_eq!(table.status_flags(fd), Some(0x2_8400));
        assert!(table.set_status(copy, false, false));
        assert_eq!(table.get(fd).unwrap().flags, CLOEXEC | 0x8000);
        assert_eq!(table.get(copy).unwrap().flags, 0x8000);
        assert!(!table.set_status(-1, true, true));
    }

    #[test]
    fn append_is_reported_for_devices_and_standard_streams() {
        let mut table = Descriptors::default();
        let null = table.open_null(APPEND | 2).unwrap();
        let random = table.open_urandom(APPEND).unwrap();
        assert_eq!(table.status_flags(null), Some(0x2_0402));
        assert_eq!(table.status_flags(random), Some(0x2_0400));
        assert!(table.set_status(1, true, false));
        assert_eq!(table.status_flags(1), Some(0x401));
        assert!(table.set_nonblocking(1, true));
        assert_eq!(table.status_flags(1), Some(0xc01));
        assert!(table.set_status(1, false, false));
        assert_eq!(table.status_flags(1), Some(1));
    }

    #[test]
    fn status_flags_follow_open_file_kind_across_standard_slot_replacement() {
        let mut table = Descriptors::default();
        assert_eq!(table.duplicate_to(1, 5, true), Ok(Some(5)));
        assert!(table.set_nonblocking(5, true));
        assert_eq!(table.status_flags(1), Some(0x801));
        assert_eq!(table.status_flags(5), Some(0x801));
        let random = table.open_urandom(CLOEXEC | NONBLOCK).unwrap();
        assert_eq!(table.status_flags(random), Some(0x2_0800));
        let snapshot = table
            .open_snapshot(CLOEXEC | NONBLOCK | 0x8000, vec![1])
            .unwrap();
        assert_eq!(table.duplicate_to(snapshot, 1, false), Ok(Some(1)));
        assert_eq!(table.status_flags(1), Some(0x2_8800));
        assert!(table.set_nonblocking(1, false));
        assert_eq!(table.status_flags(snapshot), Some(0x2_8000));
        assert_eq!(table.get(snapshot).unwrap().flags, CLOEXEC | 0x8000);
        assert_eq!(table.status_flags(5), Some(0x801));
    }

    #[test]
    fn device_identity_tracks_duplicates_across_replacement_and_reuse() {
        let mut table = Descriptors::default();
        assert_eq!(table.same_open_file(1, 1), Some(true));
        assert_eq!(table.same_open_file(1, 2), Some(false));
        assert_eq!(table.duplicate_to(1, 2, true), Ok(Some(2)));
        assert_eq!(table.same_open_file(1, 2), Some(true));
        assert_ne!(table.get(1), table.get(2));
        let first = table.open_urandom(0).unwrap();
        let second = table.open_urandom(0).unwrap();
        assert_eq!(table.same_open_file(first, second), Some(false));
        assert_eq!(table.duplicate_to(first, 1, false), Ok(Some(1)));
        assert_eq!(table.same_open_file(1, 2), Some(false));
        assert_eq!(table.same_open_file(1, first), Some(true));
        assert!(table.close(first));
        assert_eq!(table.same_open_file(1, first), None);
        assert_eq!(table.open_urandom(0), Ok(first));
        assert_eq!(table.same_open_file(first, 1), Some(false));
        assert_eq!(table.same_open_file(-1, 1), None);
        assert_eq!(table.same_open_file(1, i32::MAX), None);
    }

    #[test]
    fn snapshot_identity_ignores_equal_contents_and_descriptor_flags() {
        let mut table = Descriptors::default();
        let first = table.open_snapshot(0, vec![1]).unwrap();
        let second = table.open_snapshot(0, vec![1]).unwrap();
        assert_eq!(table.same_open_file(first, second), Some(false));
        assert_eq!(table.same_open_file(first, 0), Some(false));
        let copy = table.duplicate(first).unwrap().unwrap();
        assert!(table.set_cloexec(copy, true));
        assert_eq!(table.same_open_file(first, copy), Some(true));
        assert!(table.close(first));
        assert_eq!(table.same_open_file(first, copy), None);
        assert_eq!(table.open_snapshot(0, vec![1]), Ok(first));
        assert_eq!(table.same_open_file(first, copy), Some(false));
    }

    #[test]
    fn duplicate_from_skips_lower_holes_and_checks_source_before_range() {
        let mut table = Descriptors::new(8);
        assert_eq!(table.limit(), 8);
        assert_eq!(table.duplicate_from(1, 6, true), Ok(Some(6)));
        assert_eq!(table.duplicate_from(1, 6, false), Ok(Some(7)));
        assert_eq!(table.get(6).unwrap().flags, CLOEXEC | 1);
        assert_eq!(table.get(7), table.get(1));
        for minimum in [6, 8, u32::MAX] {
            assert_eq!(
                table.duplicate_from(2, minimum, true),
                Err(OpenError::Limit)
            );
            assert_eq!(table.duplicate_from(3, minimum, false), Ok(None));
        }
        assert_eq!(table.duplicate_from(2, 4, false), Ok(Some(4)));
        assert_eq!(table.duplicate_from(2, 4, false), Ok(Some(5)));
        assert_eq!(table.duplicate(2), Ok(Some(3)));
        assert_eq!(table.get(6).unwrap().target, Target::Standard(1));
    }

    #[test]
    fn cloexec_changes_are_local_to_each_descriptor() {
        let mut table = Descriptors::new(8);
        let fd = table.open_snapshot(0x800, b"abc".to_vec()).unwrap();
        assert_eq!(table.duplicate_from(fd, 6, true), Ok(Some(6)));
        assert!(table.set_cloexec(fd, true));
        assert!(table.set_cloexec(6, false));
        assert_eq!(table.get(fd).unwrap().flags, 0x800 | CLOEXEC);
        assert_eq!(table.get(6).unwrap().flags, 0x800);
        assert!(table.advance_snapshot(6, 1));
        assert_eq!(table.snapshot_position(fd), Some(1));
        assert!(table.set_cloexec(1, true));
        assert_eq!(table.get(1).unwrap().flags, 1 | CLOEXEC);
        assert!(table.set_cloexec(1, false));
        assert_eq!(table.get(1).unwrap().flags, 1);
        for bad in [-1, 4, 8, i32::MAX] {
            assert!(!table.set_cloexec(bad, true));
        }
    }

    #[test]
    fn positioned_access_and_eof_do_not_change_logical_position() {
        let mut table = Descriptors::default();
        let fd = table.open_snapshot(0, b"abc".to_vec()).unwrap();
        let max = i64::MAX as u64;
        for cursor in [3, 4, 1_u64 << 40, max] {
            assert!(table.set_snapshot_position(fd, cursor));
            assert_eq!(table.snapshot_at(fd, 1), Some(&b"bc"[..]));
            assert_eq!(table.snapshot_at(fd, u64::MAX), Some(&b""[..]));
            assert_eq!(table.snapshot_remaining(fd), Some(&b""[..]));
            assert!(table.advance_snapshot(fd, 0));
            assert!(!table.advance_snapshot(fd, 1));
            assert!(!table.set_snapshot_position(fd, max + 1));
            assert_eq!(table.snapshot_position(fd), Some(cursor));
        }
        assert!(table.set_snapshot_position(fd, 2));
        assert_eq!(table.snapshot_remaining(fd), Some(&b"c"[..]));
        for bad in [-1, 0, 1, 2, i32::MAX] {
            assert_eq!(table.snapshot_position(bad), None);
            assert_eq!(table.snapshot_at(bad, 0), None);
            assert!(!table.set_snapshot_position(bad, 0));
        }
    }

    #[test]
    fn device_duplicates_clear_only_cloexec_and_validate_before_allocating() {
        let mut table = Descriptors::new(5);
        assert_eq!(table.open_urandom(0x8_0802), Ok(3));
        assert_eq!(table.duplicate(3), Ok(Some(4)));
        assert_eq!(
            table.get(4),
            Some(Descriptor {
                target: Target::Urandom,
                flags: 0x802
            })
        );
        assert_eq!(table.get(3).unwrap().flags, 0x8_0802);
        assert_eq!(table.duplicate(-1), Ok(None));
        assert_eq!(table.duplicate(i32::MAX), Ok(None));
        assert_eq!(table.duplicate(3), Err(OpenError::Limit));
        assert!(table.close(4));
        assert_eq!(table.duplicate(4), Ok(None));
        assert_eq!(table.duplicate(2), Ok(Some(4)));
        assert_eq!(table.get(4), table.get(2));
        assert!(table.close(2));
        assert_eq!(table.get(4).unwrap().target, Target::Standard(2));
    }
}
