//! Guest-only descriptors for streams, devices and read-only process data.
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod dup_tests;
#[cfg(test)]
mod fcntl_tests;
#[cfg(test)]
mod ioctl_tests;
#[cfg(test)]
mod mount_tests;
#[cfg(test)]
mod null_tests;
#[cfg(test)]
mod open_probe_tests;
#[cfg(test)]
mod position_tests;
pub(crate) mod procfs;
mod sync;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod truncate_tests;
mod unlink;
mod vector;
#[cfg(test)]
mod vector_tests;
#[cfg(test)]
mod write_tests;
use crate::{libc_memory, syscall::Abi, Engine, Error};
const AT_FDCWD: i32 = -100;
const PATH_MAX: usize = 4096;
const F_DUPFD: u32 = 0;
const F_GETFD: u32 = 1;
const F_SETFD: u32 = 2;
const F_GETFL: u32 = 3;
const F_SETFL: u32 = 4;
const F_DUPFD_QUERY: u32 = 1027;
const F_DUPFD_CLOEXEC: u32 = 1030;
const FD_CLOEXEC: u64 = 1;
const O_CLOEXEC: u32 = 0x8_0000;
use droidvm_fs::{OpenError, Target};
const MAX_TRANSFER: u64 = 128 * 1024 * 1024;
pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "access"
            | "faccessat"
            | "open"
            | "open64"
            | "openat"
            | "openat64"
            | "mkdir"
            | "mkdirat"
            | "unlink"
            | "read"
            | "write"
            | "readv"
            | "writev"
            | "close"
            | "dup"
            | "dup2"
            | "dup3"
            | "fcntl"
            | "ioctl"
            | "__dup"
            | "lseek"
            | "lseek64"
            | "ftruncate"
            | "ftruncate64"
            | "fsync"
            | "fdatasync"
            | "pread"
            | "pread64"
            | "pwrite"
            | "pwrite64"
            | "stat"
            | "lstat"
            | "readlink"
    )
}
pub(crate) fn close(engine: &mut Engine, fd: i32) -> Result<(), Error> {
    close_abi(engine, fd, Abi::Libc)
}
fn close_abi(engine: &mut Engine, fd: i32, abi: Abi) -> Result<(), Error> {
    if !engine.descriptors.close(fd) {
        return abi.failure(engine, 9);
    }
    engine.set_ret(0)
}

// Android 16 bionic SYSCALLS.TXT:194 and android16-6.12 fs/open.c:157–209.
// Check the signed length before fdget. The open file, including an
// unlinked one, owns the data. Neither growth nor shrinkage updates f_pos.
pub(crate) fn ftruncate(engine: &mut Engine, fd: i32, length: i64) -> Result<(), u32> {
    if length < 0 {
        return Err(22);
    }
    let file = engine.descriptors.get(fd).ok_or(9_u32)?;
    if file.target != Target::Writable || !file.writable() {
        return Err(22);
    }
    let size = usize::try_from(length).map_err(|_| 27_u32)?;
    engine.descriptors.writable_truncate(fd, size)
}

fn duplicate(engine: &mut Engine, fd: i32, abi: Abi) -> Result<(), Error> {
    let result = engine.descriptors.duplicate(fd);
    duplicate_result(engine, result, abi)
}

// Android 16 libc/bionic/dup.cpp and android16-6.12 fs/file.c ksys_dup3.
// dup2 permits identical valid descriptors and never changes their flags.
// dup3 rejects an identical pair or unknown flags before looking up either fd.
fn duplicate_to(
    engine: &mut Engine,
    source: i32,
    target: i32,
    flags: Option<u32>,
    abi: Abi,
) -> Result<(), Error> {
    if flags.is_some_and(|bits| bits & !O_CLOEXEC != 0 || source == target) {
        return abi.failure(engine, 22);
    }
    let result = engine
        .descriptors
        .duplicate_to(source, target, flags == Some(O_CLOEXEC));
    duplicate_result(engine, result, abi)
}

fn duplicate_result(
    engine: &mut Engine,
    result: Result<Option<i32>, OpenError>,
    abi: Abi,
) -> Result<(), Error> {
    match result {
        Ok(Some(copy)) => engine.set_ret(copy as u64),
        Ok(None) => abi.failure(engine, 9),
        Err(OpenError::Limit) => abi.failure(engine, 24),
        Err(OpenError::Memory) => abi.failure(engine, 12),
        Err(OpenError::Errno(errno)) => abi.failure(engine, errno),
        Err(OpenError::UnsupportedFlags(_)) => Err(Error::Allocation(
            "invalid duplicate descriptor flags".into(),
        )),
    }
}

// android16-6.12 fs/ioctl.c: validate the descriptor before touching user memory.
fn ioctl(engine: &mut Engine, fd: i32, command: u32, arg: u64, abi: Abi) -> Result<(), Error> {
    const FIONBIO: u32 = 0x5421;
    const FIONCLEX: u32 = 0x5450;
    const FIOCLEX: u32 = 0x5451;
    if engine.descriptors.get(fd).is_none() {
        return abi.failure(engine, 9);
    }
    let updated = match command {
        FIONCLEX | FIOCLEX => engine.descriptors.set_cloexec(fd, command == FIOCLEX),
        FIONBIO => {
            let enabled = match libc_memory::read(engine, arg, 4) {
                Ok(bytes) => bytes != [0; 4],
                Err(error) if memory_fault(&error) => return abi.failure(engine, 14),
                Err(error) => return Err(error),
            };
            engine.descriptors.set_nonblocking(fd, enabled)
        }
        _ => return Err(Error::UnsupportedImport(format!("ioctl(cmd={command:#x})"))),
    };
    if !updated {
        return abi.failure(engine, 9);
    }
    engine.set_ret(0)
}

// android16-6.12 fs/fcntl.c do_fcntl and fs/file.c f_dupfd.
// Close-on-exec belongs to the descriptor, not the shared open file.
fn fcntl(engine: &mut Engine, fd: i32, command: u32, arg: u64, abi: Abi) -> Result<(), Error> {
    let Some(desc) = engine.descriptors.get(fd) else {
        return abi.failure(engine, 9);
    };
    match command {
        F_DUPFD_QUERY => match engine.descriptors.same_open_file(fd, arg as i32) {
            Some(same) => engine.set_ret(u64::from(same)),
            None => abi.failure(engine, 9),
        },
        F_GETFL => match engine.descriptors.status_flags(fd) {
            Some(flags) => engine.set_ret(u64::from(flags)),
            None => abi.failure(engine, 9),
        },
        F_SETFL => set_status(engine, fd, desc.target, arg as u32, abi),
        F_GETFD => engine.set_ret(u64::from(desc.flags & O_CLOEXEC != 0)),
        F_SETFD => {
            if !engine.descriptors.set_cloexec(fd, arg & FD_CLOEXEC != 0) {
                return abi.failure(engine, 9);
            }
            engine.set_ret(0)
        }
        F_DUPFD | F_DUPFD_CLOEXEC => {
            let minimum = arg as u32;
            if minimum as usize >= engine.descriptors.limit() {
                return abi.failure(engine, 22);
            }
            let result = engine
                .descriptors
                .duplicate_from(fd, minimum, command == F_DUPFD_CLOEXEC);
            duplicate_result(engine, result, abi)
        }
        _ => Err(Error::UnsupportedImport(format!("fcntl(cmd={command})"))),
    }
}

// Linux setfl ignores access mode and open-time flags. Validate all
// mutable requests before changing the shared open file description.
fn set_status(
    engine: &mut Engine,
    fd: i32,
    target: Target,
    flags: u32,
    abi: Abi,
) -> Result<(), Error> {
    const O_APPEND: u32 = 0x400;
    const O_NONBLOCK: u32 = 0x800;
    const FASYNC: u32 = 0x2000;
    const O_DIRECT: u32 = 0x1_0000; // arm64 UAPI
    const O_NOATIME: u32 = 0x4_0000;
    if flags & O_NOATIME != 0 {
        return Err(Error::UnsupportedImport(
            "F_SETFL O_NOATIME ownership".into(),
        ));
    }
    if flags & O_DIRECT != 0 {
        if matches!(target, Target::Standard(_)) {
            return Err(Error::UnsupportedImport(
                "F_SETFL O_DIRECT on a standard stream".into(),
            ));
        }
        return abi.failure(engine, 22);
    }
    if flags & FASYNC != 0 && !matches!(target, Target::Null | Target::Snapshot | Target::Regular) {
        return Err(Error::UnsupportedImport("F_SETFL asynchronous I/O".into()));
    }
    if !engine
        .descriptors
        .set_status(fd, flags & O_APPEND != 0, flags & O_NONBLOCK != 0)
    {
        return abi.failure(engine, 9);
    }
    engine.set_ret(0)
}

// android16-6.12 fs/read_write.c and fs/seq_file.c. The current
// snapshots model proc single_open files. SEEK_END is invalid for them.
pub(crate) fn seek(
    engine: &mut Engine,
    fd: i32,
    offset: i64,
    whence: u32,
    abi: Abi,
) -> Result<(), Error> {
    let Some(desc) = engine.descriptors.get(fd) else {
        return abi.failure(engine, 9);
    };
    if whence > 4 {
        return abi.failure(engine, 22);
    }
    match desc.target {
        Target::Standard(_) => abi.failure(engine, 29),
        Target::ProcSelfFd => {
            let position = match whence {
                0 => u64::try_from(offset).ok(),
                1 => engine
                    .descriptors
                    .directory_position(fd)
                    .and_then(|p| p.checked_add_signed(offset)),
                _ => None,
            };
            match position {
                Some(pos) if engine.descriptors.set_directory_position(fd, pos) => {
                    engine.set_ret(pos)
                }
                _ => abi.failure(engine, 22),
            }
        }
        // random.c uses noop_llseek. urandom_read_iter never advances f_pos.
        Target::Urandom | Target::Null => engine.set_ret(0),
        Target::Writable => {
            let position = match whence {
                0 => u64::try_from(offset).ok(),
                1 => engine
                    .descriptors
                    .writable_position(fd)
                    .and_then(|pos| pos.checked_add_signed(offset)),
                // The same hole-at-EOF rule as a regular file applies here.
                2..=4 => {
                    let eof = engine.descriptors.writable_length(fd).unwrap_or(0) as u64;
                    match whence {
                        2 => eof.checked_add_signed(offset),
                        _ if offset as u64 >= eof => return abi.failure(engine, 6),
                        3 => Some(offset as u64),
                        _ => Some(eof),
                    }
                }
                _ => None,
            };
            let Some(pos) = position else {
                return abi.failure(engine, 22);
            };
            if !engine.descriptors.set_writable_position(fd, pos) {
                return abi.failure(engine, 22);
            }
            engine.set_ret(pos)
        }
        Target::Snapshot | Target::Regular => {
            let position = match whence {
                0 => u64::try_from(offset).ok(),
                1 => engine
                    .descriptors
                    .snapshot_position(fd)
                    .and_then(|pos| pos.checked_add_signed(offset)),
                // generic_file_llseek_size treats the whole file as data
                // with one virtual hole at EOF. seq_lseek has no such modes.
                2..=4 if desc.target == Target::Regular => {
                    let eof = engine
                        .descriptors
                        .snapshot_at(fd, 0)
                        .ok_or_else(|| Error::Allocation("missing regular file data".into()))?
                        .len() as u64;
                    match whence {
                        2 => eof.checked_add_signed(offset),
                        _ if offset as u64 >= eof => return abi.failure(engine, 6),
                        3 => Some(offset as u64),
                        _ => Some(eof),
                    }
                }
                _ => None,
            };
            let Some(pos) = position else {
                return abi.failure(engine, 22);
            };
            if !engine.descriptors.set_snapshot_position(fd, pos) {
                return abi.failure(engine, 22);
            }
            engine.set_ret(pos)
        }
    }
}

fn entropy(bytes: &mut [u8]) -> Result<(), Error> {
    getrandom::getrandom(bytes)
        .map_err(|error| Error::GuestAbort(format!("OS entropy unavailable: {error}")))
}
pub(crate) fn read(engine: &mut Engine, fd: i32, buffer: u64, count: u64) -> Result<(), Error> {
    read_abi(engine, fd, buffer, count, Abi::Libc)
}
fn read_abi(engine: &mut Engine, fd: i32, buffer: u64, count: u64, abi: Abi) -> Result<(), Error> {
    read_from(engine, fd, buffer, count, abi, entropy)
}
fn read_from(
    engine: &mut Engine,
    fd: i32,
    buffer: u64,
    count: u64,
    abi: Abi,
    source: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    read_at(engine, fd, buffer, count, None, abi, source)
}

// android16-6.12 GKI arm64 gki_defconfig: VA_BITS=39. This VM does not
// enable the tagged-address syscall ABI. access_ok checks only the range,
// not whether the caller's memory is mapped. The null driver never copies.
const USER_LIMIT: u64 = 1 << 39;
const MAX_RW_COUNT: u64 = i32::MAX as u64 & !(crate::PAGE - 1);

fn user_range(buffer: u64, count: u64) -> bool {
    count <= USER_LIMIT && buffer <= USER_LIMIT - count
}

// Check the original user range and signed offset before applying this
// host work limit. A snapshot cannot supply bytes past its end.
fn exceeds_read_budget(engine: &Engine, fd: i32, start: u64, count: u64) -> bool {
    count > MAX_TRANSFER
        && engine
            .descriptors
            .snapshot_at(fd, start)
            .is_none_or(|remaining| remaining.len() as u64 > MAX_TRANSFER)
}

// A writable file reads through its own cursor and mirrored bytes. Only a
// positional read leaves the shared cursor untouched.
fn read_writable(
    engine: &mut Engine,
    fd: i32,
    buffer: u64,
    count: u64,
    start: u64,
    position: Option<u64>,
    abi: Abi,
) -> Result<(), Error> {
    let mut bytes = [0_u8; crate::PAGE as usize];
    let mut offset = 0;
    while offset < count {
        let unread = engine
            .descriptors
            .writable_at(fd, start + offset)
            .ok_or_else(|| Error::Allocation("missing open file data".into()))?;
        if unread.is_empty() {
            break;
        }
        let address = buffer.checked_add(offset);
        let Some(address) = address else {
            return read_fault(engine, offset, abi);
        };
        let size = ((count - offset).min(crate::PAGE - (address & (crate::PAGE - 1))) as usize)
            .min(unread.len());
        if let Err(error) = libc_memory::access(engine, address, size as u64, true) {
            if memory_fault(&error) {
                return read_fault(engine, offset, abi);
            }
            return Err(error);
        }
        bytes[..size].copy_from_slice(&unread[..size]);
        libc_memory::write(engine, address, &bytes[..size])?;
        if position.is_none() && !engine.descriptors.advance_writable(fd, size) {
            return Err(Error::Allocation("invalid file cursor advance".into()));
        }
        offset += size as u64;
    }
    engine.set_ret(offset)
}

fn read_at(
    engine: &mut Engine,
    fd: i32,
    buffer: u64,
    count: u64,
    position: Option<u64>,
    abi: Abi,
    mut source: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    // ksys_pread64 rejects negative positions even before fdget.
    if position.is_some_and(|pos| pos > i64::MAX as u64) {
        return abi.failure(engine, 22);
    }
    let Some(descriptor) = engine.descriptors.get(fd) else {
        return abi.failure(engine, 9);
    };
    if position.is_some() && matches!(descriptor.target, Target::Standard(_)) {
        return abi.failure(engine, 29);
    }
    if !descriptor.readable() {
        return abi.failure(engine, 9);
    }
    let start = position.unwrap_or_else(|| file_position(engine, fd));
    match descriptor.target {
        // vfs_read checks access_ok before rw_verify_area, even at EOF.
        _ if !user_range(buffer, count) => abi.failure(engine, 14),
        _ if count > i64::MAX as u64 - start => abi.failure(engine, 22),
        Target::ProcSelfFd => abi.failure(engine, 21),
        Target::Null => engine.set_ret(0),
        _ if exceeds_read_budget(engine, fd, start, count) => Err(Error::Allocation(
            "guest read host byte budget exceeded".into(),
        )),
        Target::Standard(0) => crate::stdio::read_input(engine, buffer, count, abi),
        Target::Standard(_) => abi.failure(engine, 9),
        Target::Writable => read_writable(engine, fd, buffer, count, start, position, abi),
        Target::Urandom | Target::Snapshot | Target::Regular => {
            let snapshot = descriptor.target != Target::Urandom;
            let mut bytes = [0_u8; crate::PAGE as usize];
            let mut offset = 0;
            while offset < count {
                let data = if snapshot {
                    let unread = engine
                        .descriptors
                        .snapshot_at(fd, start + offset)
                        .ok_or_else(|| Error::Allocation("missing open file data".into()))?;
                    if unread.is_empty() {
                        break;
                    }
                    Some(unread)
                } else {
                    None
                };
                let available = data.map_or(bytes.len(), <[u8]>::len);
                let address = buffer.checked_add(offset);
                let Some(address) = address else {
                    return read_fault(engine, offset, abi);
                };
                let size = ((count - offset).min(crate::PAGE - (address & (crate::PAGE - 1)))
                    as usize)
                    .min(available);
                if let Err(error) = libc_memory::access(engine, address, size as u64, true) {
                    if memory_fault(&error) {
                        return read_fault(engine, offset, abi);
                    }
                    return Err(error);
                }
                if let Some(unread) = data {
                    bytes[..size].copy_from_slice(&unread[..size]);
                } else {
                    source(&mut bytes[..size])?;
                }
                libc_memory::write(engine, address, &bytes[..size])?;
                if snapshot && position.is_none() && !engine.descriptors.advance_snapshot(fd, size)
                {
                    return Err(Error::Allocation("invalid file cursor advance".into()));
                }
                offset += size as u64;
            }
            engine.set_ret(offset)
        }
    }
}
pub(crate) fn memory_fault(error: &Error) -> bool {
    matches!(
        error,
        Error::Allocation(_)
            | Error::Unicorn(
                unicorn_engine::uc_error::READ_UNMAPPED
                    | unicorn_engine::uc_error::WRITE_UNMAPPED
                    | unicorn_engine::uc_error::READ_PROT
                    | unicorn_engine::uc_error::WRITE_PROT
            )
    )
}

fn file_position(engine: &Engine, fd: i32) -> u64 {
    engine
        .descriptors
        .snapshot_position(fd)
        .or_else(|| engine.descriptors.writable_position(fd))
        .unwrap_or(0)
}

fn read_fault(engine: &mut Engine, completed: u64, abi: Abi) -> Result<(), Error> {
    if completed == 0 {
        abi.failure(engine, 14)
    } else {
        engine.set_ret(completed)
    }
}
pub(crate) fn write(engine: &mut Engine, fd: i32, buffer: u64, count: u64) -> Result<(), Error> {
    write_abi(engine, fd, buffer, count, Abi::Libc)
}
fn write_abi(engine: &mut Engine, fd: i32, buffer: u64, count: u64, abi: Abi) -> Result<(), Error> {
    write_at(engine, fd, buffer, count, None, abi)
}

// android16-6.12 fs/read_write.c:797–820, asm-generic/unistd.h:182–183.
// ksys_pwrite64 checks the signed offset before fdget, then FMODE_PWRITE
// before vfs_write checks the access mode and user range.
fn write_at(
    engine: &mut Engine,
    fd: i32,
    buffer: u64,
    count: u64,
    requested: Option<u64>,
    abi: Abi,
) -> Result<(), Error> {
    if requested.is_some_and(|pos| pos > i64::MAX as u64) {
        return abi.failure(engine, 22);
    }
    let Some(descriptor) = engine.descriptors.get(fd) else {
        return abi.failure(engine, 9);
    };
    if requested.is_some() && matches!(descriptor.target, Target::Standard(_)) {
        return abi.failure(engine, 29);
    }
    if !descriptor.writable() {
        return abi.failure(engine, 9);
    }
    if !user_range(buffer, count) {
        return abi.failure(engine, 14);
    }
    // android16-6.12 fs/read_write.c:449–474,664–686,1745–1793.
    // Verify the requested range before resolving O_APPEND to the current EOF.
    let position = requested.or_else(|| engine.descriptors.writable_position(fd));
    if position.is_some_and(|pos| count > i64::MAX as u64 - pos) {
        return abi.failure(engine, 22);
    }
    match descriptor.target {
        Target::Null => engine.set_ret(count.min(MAX_RW_COUNT)),
        Target::Writable => {
            if count == 0 {
                return engine.set_ret(0);
            }
            let start = if descriptor.flags & 0x400 != 0 {
                engine.descriptors.writable_length(fd).map(|n| n as u64)
            } else {
                position
            }
            .ok_or_else(|| Error::Allocation("missing writable file state".into()))?;
            let limit = droidvm_fs::MAX_WRITABLE_FILE as u64;
            if start >= limit {
                return abi.failure(engine, 27);
            }
            write_writable(
                engine,
                fd,
                buffer,
                count.min(limit - start),
                start,
                requested.is_none(),
                abi,
            )
        }
        _ if count > MAX_TRANSFER => Err(Error::Allocation(
            "guest write host byte budget exceeded".into(),
        )),
        Target::Standard(index @ 1..=2) => {
            crate::stdio::write_output(engine, usize::from(index) - 1, buffer, count, abi)
        }
        Target::Standard(_) | Target::Snapshot | Target::Regular | Target::ProcSelfFd => {
            abi.failure(engine, 9)
        }
        Target::Urandom => Err(Error::UnsupportedImport(
            "urandom entropy-pool write".into(),
        )),
    }
}

fn write_writable(
    engine: &mut Engine,
    fd: i32,
    buffer: u64,
    count: u64,
    start: u64,
    advance: bool,
    abi: Abi,
) -> Result<(), Error> {
    let mut offset = 0;
    while offset < count {
        // user_range checked the entire input. Copy just one mapped page
        // at a time so a later fault preserves bytes already committed.
        let address = buffer + offset;
        let size = (count - offset).min(crate::PAGE - (address & (crate::PAGE - 1)));
        let chunk = match libc_memory::read(engine, address, size as usize) {
            Ok(chunk) => chunk,
            Err(error) if !memory_fault(&error) => return Err(error),
            Err(_) => return write_fault(engine, offset, 14, abi),
        };
        if let Err(errno) =
            engine
                .descriptors
                .writable_write_at(fd, (start + offset) as usize, &chunk)
        {
            return write_fault(engine, offset, errno, abi);
        }
        offset += size;
        if advance && !engine.descriptors.set_writable_position(fd, start + offset) {
            return Err(Error::Allocation("invalid file cursor advance".into()));
        }
    }
    engine.set_ret(offset)
}

fn write_fault(engine: &mut Engine, completed: u64, errno: u32, abi: Abi) -> Result<(), Error> {
    if completed == 0 {
        abi.failure(engine, errno)
    } else {
        engine.set_ret(completed)
    }
}
fn overlaps_writable(root: &droidvm_fs::Writable, path: &[u8]) -> bool {
    root.contains(path)
        || root
            .root()
            .strip_prefix(path)
            .is_some_and(|suffix| suffix.starts_with(b"/"))
}

impl Engine {
    pub(crate) fn check_read_only_mount(&self, path: &[u8]) -> Result<(), Error> {
        if self
            .writable
            .iter()
            .any(|root| overlaps_writable(root, path))
        {
            return Err(Error::DeviceProfile(
                "read-only mount overlaps writable directory".into(),
            ));
        }
        Ok(())
    }

    /// Install a complete flat guest directory of immutable files. Each name is
    /// a single relative component. No guest path is ever opened on the host.
    pub fn mount_read_only(
        &mut self,
        directory: &[u8],
        files: impl IntoIterator<Item = (Vec<u8>, std::sync::Arc<[u8]>)>,
    ) -> Result<(), Error> {
        self.check_read_only_mount(directory)?;
        self.mounts
            .install(directory, files)
            .map_err(|reason| Error::DeviceProfile(reason.into()))
    }

    /// Declare guest paths that do not exist on the modeled device.
    ///
    /// A stock device reports ENOENT for a name no directory holds, and the
    /// guest distinguishes that from an environment it cannot see. Declaring
    /// the absent names explicitly keeps that distinction without widening the
    /// modeled surface: every other path still fails as unmodeled.
    pub fn declare_absent_paths(
        &mut self,
        paths: impl IntoIterator<Item = Vec<u8>>,
    ) -> Result<(), Error> {
        for path in paths {
            if !path.starts_with(b"/") || path.len() >= PATH_MAX {
                return Err(Error::DeviceProfile("invalid absent guest path".into()));
            }
            if self.proc_self_files.contains_key(&path) {
                return Err(Error::DeviceProfile(
                    "guest proc file is already bound".into(),
                ));
            }
            if path == b"/proc/version" && self.proc_version().is_ok() {
                return Err(Error::DeviceProfile(
                    "guest /proc/version is already bound".into(),
                ));
            }
            if !self.absent_paths.contains(&path) {
                self.absent_paths
                    .try_reserve(1)
                    .map_err(|_| Error::Allocation("absent path registry failed".into()))?;
                self.absent_paths.push(path);
            }
        }
        Ok(())
    }

    /// Declare one guest-writable directory subtree.
    ///
    /// The guest may create, read, extend and truncate regular files directly
    /// beneath this root. Bytes stay in the VM and are never written to a host
    /// path; a caller reads them back explicitly. Paths outside every declared
    /// root remain unmodeled, so a guessed name cannot reach the host.
    pub fn mount_writable(&mut self, directory: &[u8]) -> Result<(), Error> {
        let writable = droidvm_fs::Writable::new(directory)
            .map_err(|reason| Error::DeviceProfile(reason.into()))?;
        if self
            .writable
            .iter()
            .any(|existing| overlaps_writable(existing, directory))
            || self
                .mounts
                .roots()
                .any(|path| overlaps_writable(&writable, path))
        {
            return Err(Error::DeviceProfile(
                "overlapping writable guest directory".into(),
            ));
        }
        self.writable
            .try_reserve(1)
            .map_err(|_| Error::Allocation("writable root registry allocation failed".into()))?;
        self.writable.push(writable);
        Ok(())
    }

    /// The declared writable root containing `path` beneath it at any depth.
    pub(crate) fn writable_root(&self, path: &[u8]) -> Option<&droidvm_fs::Writable> {
        self.writable
            .iter()
            .find(|writable| writable.is_direct_child(path))
    }

    /// Return permission bits for a guest writable root or a directory beneath it.
    /// Files, missing directories and paths outside writable mounts return `None`.
    pub fn writable_directory_permissions(&self, path: &str) -> Option<u32> {
        self.writable
            .iter()
            .find_map(|root| root.directory_permissions(path.as_bytes()))
    }

    /// Copy the current bytes of a guest-writable file back to the host.
    pub fn writable_file_bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.writable_root(path.as_bytes())?.read(path.as_bytes())
    }

    /// Seed one file inside a declared writable root before the guest runs.
    ///
    /// This models storage a real device would already hold. The path must be
    /// a file name beneath a declared root; nothing outside is created.
    pub fn seed_writable_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let writable = self
            .writable_root(path.as_bytes())
            .ok_or_else(|| Error::DeviceProfile("path is outside every writable root".into()))?;
        writable
            .create(path.as_bytes(), bytes.to_vec())
            .map_err(|errno| Error::DeviceProfile(format!("writable seed failed: {errno}")))
    }

    /// Seed one directory inside a declared writable root before the guest runs.
    ///
    /// This models a directory a real device would already hold. The path must
    /// lie beneath a declared root; nothing outside is created.
    pub fn seed_writable_directory(&mut self, path: &str) -> Result<(), Error> {
        let writable = self
            .writable_root(path.as_bytes())
            .ok_or_else(|| Error::DeviceProfile("path is outside every writable root".into()))?;
        writable
            .create_directory(path.as_bytes())
            .map_err(|errno| Error::DeviceProfile(format!("writable seed failed: {errno}")))
    }
}

fn with_path(
    engine: &mut Engine,
    dir: i32,
    pointer: u64,
    abi: Abi,
    operation: impl FnOnce(&mut Engine, &[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut path = [0_u8; PATH_MAX];
    for i in 0..path.len() {
        let Some(address) = pointer.checked_add(i as u64) else {
            return abi.failure(engine, 14);
        };
        let byte = match libc_memory::read(engine, address, 1) {
            Ok(value) => value[0],
            Err(error) if memory_fault(&error) => return abi.failure(engine, 14),
            Err(error) => return Err(error),
        };
        if byte == 0 {
            let path = &path[..i];
            if path.is_empty() {
                return abi.failure(engine, 2);
            }
            if !path.starts_with(b"/") && dir != AT_FDCWD {
                let error = if engine.descriptors.get(dir).is_some() {
                    20
                } else {
                    9
                };
                return abi.failure(engine, error);
            }
            return operation(engine, path);
        }
        path[i] = byte;
    }
    abi.failure(engine, 36)
}

fn valid_access_mode(mode: u32) -> bool {
    mode & !7 == 0
}

/// Check a guest path (without its NUL terminator) without changing the guest ABI.
/// Mode zero requests `F_OK`. Only modeled failures yield an errno.
pub(crate) fn access_path(
    engine: &Engine,
    path: &[u8],
    mode: u32,
) -> Result<Result<(), u32>, Error> {
    if !valid_access_mode(mode) {
        return Ok(Err(22));
    }
    let writable = engine.writable.iter().find(|store| store.contains(path));
    let allowed = match (path_kind(engine, path)?, writable) {
        (Ok(PathKind::Directory), Some(store)) => {
            (store
                .directory_permissions(path)
                .ok_or_else(|| Error::UnsupportedImport("missing directory permissions".into()))?
                >> 6)
                & 7
        }
        // android16-6.12 fs/open.c:466–511 and fs/namei.c:345–356.
        // The application owns the files on its guest writable mount.
        (Ok(PathKind::Regular), Some(store)) => {
            let (_, permissions) = store.file_metadata(path).ok_or_else(|| {
                Error::UnsupportedImport("missing regular file permissions".into())
            })?;
            (permissions >> 6) & 7
        }
        (Ok(PathKind::Device), _) => 6,
        (Ok(PathKind::Regular), _) => 4,
        (Ok(PathKind::Directory), _) => 5,
        (Err(errno), _) => return Ok(Err(errno)),
    };
    Ok(if mode & !allowed == 0 {
        Ok(())
    } else {
        Err(13)
    })
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum PathKind {
    Device,
    Regular,
    Directory,
}

/// Resolve only modeled guest paths. A lazy file has a type even before its
/// contents are read. Character devices have neither regular nor directory bits.
pub(crate) fn path_kind(engine: &Engine, path: &[u8]) -> Result<Result<PathKind, u32>, Error> {
    if path.is_empty() {
        return Ok(Err(2));
    }
    if path.len() >= PATH_MAX {
        return Ok(Err(36));
    }
    // A path the caller declared absent answers ENOENT, which is what a stock
    // device reports for a name no directory holds. An undeclared path stays
    // unmodeled instead, so this never widens the engine's modeled surface.
    if engine
        .absent_paths
        .iter()
        .any(|absent| absent.as_slice() == path)
    {
        return Ok(Err(2));
    }
    if let Some(store) = engine.writable.iter().find(|store| store.contains(path)) {
        if store.is_directory(path) {
            return Ok(Ok(PathKind::Directory));
        }
        if !store.is_direct_child(path) {
            return Err(Error::UnsupportedImport(
                "invalid path below writable mount".into(),
            ));
        }
        if store.has_file(path) {
            return Ok(Ok(PathKind::Regular));
        }
        for end in (store.root().len() + 1..path.len()).filter(|&i| path[i] == b'/') {
            if store.has_file(&path[..end]) {
                return Ok(Err(20));
            }
        }
        return Ok(Err(2));
    }
    let kind = match path {
        b"/dev/null" | b"/dev/urandom" => PathKind::Device,
        p if procfs::snapshot_path(p) => {
            engine.guest_proc_file(p)?;
            PathKind::Regular
        }
        b"/proc/self/fd" => PathKind::Directory,
        b"/proc/meminfo"
        | b"/proc/self/status"
        | b"/proc/mounts"
        | b"/proc/self/mounts"
        | b"/proc/self/cmdline" => PathKind::Regular,
        b"/proc/version" => {
            engine.proc_version()?;
            PathKind::Regular
        }
        crate::properties::IF_INET6 => {
            // An unbound interface table stays unmodeled rather than
            // reporting an empty or invented one.
            if engine.properties.if_inet6().is_none() {
                return Err(Error::UnsupportedImport(
                    "unbound guest ipv6 interface table".into(),
                ));
            }
            PathKind::Regular
        }
        _ if engine.properties.cpu_node(path)?.is_some() => PathKind::Regular,
        _ if path.starts_with(crate::properties::SOC_PREFIX) => {
            // An unbound soc node stays unmodeled rather than reporting a guess.
            if engine.properties.soc(path).is_none() {
                return Err(Error::UnsupportedImport(format!(
                    "unbound guest sysfs node: {}",
                    String::from_utf8_lossy(path)
                )));
            }
            PathKind::Regular
        }
        _ => match engine.mounts.lookup(path) {
            Some(Ok(droidvm_fs::Mounted::File(_) | droidvm_fs::Mounted::Lazy(_))) => {
                PathKind::Regular
            }
            Some(Ok(droidvm_fs::Mounted::Directory)) => PathKind::Directory,
            Some(Err(errno)) => return Ok(Err(errno)),
            None => {
                return Err(Error::UnsupportedImport(format!(
                    "access unmodeled guest path: {}",
                    String::from_utf8_lossy(path)
                )))
            }
        },
    };
    Ok(Ok(kind))
}

// Android 16 fs/open.c do_faccessat. Check the requested mode before
// reading guest memory.
fn access_at(
    engine: &mut Engine,
    dir: i32,
    pointer: u64,
    mode: u32,
    abi: Abi,
) -> Result<(), Error> {
    if !valid_access_mode(mode) {
        return abi.failure(engine, 22);
    }
    with_path(
        engine,
        dir,
        pointer,
        abi,
        |engine, path| match access_path(engine, path, mode)? {
            Ok(()) => engine.set_ret(0),
            Err(errno) => abi.failure(engine, errno),
        },
    )
}

/// Open in the guest descriptor namespace without publishing a syscall result.
/// The inner error is a guest errno. Unsupported operations and backing-source
/// failures remain engine errors for both Java callers and the syscall ABI.
pub(crate) fn open_path(
    engine: &mut Engine,
    path: &[u8],
    flags: u32,
) -> Result<Result<i32, u32>, Error> {
    if path.is_empty() {
        return Ok(Err(2));
    }
    if path.len() >= PATH_MAX {
        return Ok(Err(36));
    }
    if path.contains(&0) {
        return Err(Error::UnsupportedImport(
            "embedded NUL in guest open path".into(),
        ));
    }
    let result = if path == crate::properties::IF_INET6 {
        let bytes = engine
            .properties
            .if_inet6()
            .ok_or_else(|| Error::UnsupportedImport("unbound guest ipv6 interface table".into()))?;
        engine.descriptors.open_snapshot(flags, bytes)
    } else if let Some(bytes) = engine.properties.soc(path) {
        engine.descriptors.open_snapshot(flags, bytes.to_vec())
    } else if path == b"/dev/urandom" {
        engine.descriptors.open_urandom(flags)
    } else if path == b"/dev/null" {
        engine.descriptors.open_null(flags)
    } else if let Some(bytes) = engine.properties.cpu_node(path)? {
        if matches!(flags & 3, 1 | 2) || flags & 0x200 != 0 {
            return Ok(Err(13));
        }
        engine.descriptors.open_named_snapshot(flags, bytes, path)
    } else if path == b"/proc/self/fd" {
        engine.descriptors.open_fd_directory(flags)
    } else if matches!(path, b"/proc/mounts" | b"/proc/self/mounts") {
        let bytes = procfs::mounts(engine);
        engine.descriptors.open_named_snapshot(flags, bytes, path)
    } else if path == b"/proc/version" || procfs::snapshot_path(path) {
        return open_proc_snapshot(engine, path, flags);
    } else if path == b"/proc/meminfo" {
        let bytes = procfs::meminfo(engine)?;
        engine.descriptors.open_named_snapshot(flags, bytes, path)
    } else if path == b"/proc/self/cmdline" {
        if matches!(flags & 3, 1 | 2) || flags & 0x200 != 0 {
            return Ok(Err(13));
        }
        let bytes = procfs::cmdline(engine)?;
        engine.descriptors.open_named_snapshot(flags, bytes, path)
    } else if path == b"/proc/self/status" {
        let bytes = procfs::status(engine)?;
        engine.descriptors.open_named_snapshot(flags, bytes, path)
    } else if let Some(writable) = engine.writable_root(path).cloned() {
        return open_writable(engine, writable, path, flags);
    } else if let Some(node) = engine.mounts.lookup(path) {
        let bytes = match node {
            Err(errno) => return Ok(Err(errno)),
            Ok(droidvm_fs::Mounted::Directory) => {
                return Err(Error::UnsupportedImport("open guest directory".into()))
            }
            Ok(_) if matches!(flags & 3, 1 | 2) || flags & 0x200 != 0 => {
                return Ok(Err(13));
            }
            Ok(droidvm_fs::Mounted::File(bytes)) => bytes,
            Ok(droidvm_fs::Mounted::Lazy(source)) => source.read()?,
        };
        engine.descriptors.open_named_regular(flags, bytes, path)
    } else {
        // Diagnostics never echo arbitrary application paths.
        let target = match path {
            b"/proc/self/auxv" => "proc auxiliary vector",
            b"/proc/cpuinfo" => "proc cpuinfo",
            // The path is part of the report: an unmodeled path is an engine
            // gap, and the caller has to be able to see which path asked.
            _ => {
                return Err(Error::UnsupportedImport(format!(
                    "open unmodeled guest path: {}",
                    String::from_utf8_lossy(path)
                )))
            }
        };
        return Err(Error::UnsupportedImport(format!("open {target}")));
    };
    open_error(result)
}

fn open_writable(
    engine: &mut Engine,
    root: droidvm_fs::Writable,
    path: &[u8],
    flags: u32,
) -> Result<Result<i32, u32>, Error> {
    if root.has_file(path) {
        // android16-6.12 fs/open.c:1218,1295, fs/namei.c:3336–3373.
        // O_TRUNC requires write permission before modifying the file.
        let mut mode = match flags & 3 {
            0 => 4,
            1 => 2,
            _ => 6,
        };
        if flags & 0x200 != 0 {
            mode |= 2;
        }
        if let Err(errno) = access_path(engine, path, mode)? {
            return Ok(Err(errno));
        }
        if flags & 0x200 != 0 {
            if let Err(errno) = root.truncate(path, 0) {
                return Ok(Err(errno));
            }
        }
    } else if flags & 0x40 != 0 {
        if let Err(errno) = root.create(path, Vec::new()) {
            return Ok(Err(errno));
        }
    } else {
        return Ok(Err(2));
    }
    // Descriptors hold a handle to the inode, not a second copy of the file.
    open_error(
        engine
            .descriptors
            .open_writable(flags, Vec::new(), root, path.to_vec()),
    )
}

fn open_proc_snapshot(
    engine: &mut Engine,
    path: &[u8],
    flags: u32,
) -> Result<Result<i32, u32>, Error> {
    if engine.absent_paths.iter().any(|p| p == path) {
        return Ok(Err(2));
    }
    let bytes = if path == b"/proc/version" {
        engine.proc_version()?
    } else {
        engine.guest_proc_file(path)?
    };
    if flags & 0x10000 != 0 {
        return Ok(Err(20));
    }
    if matches!(flags & 3, 1 | 2) || flags & 0x200 != 0 {
        return Ok(Err(13));
    }
    let bytes = bytes.to_vec();
    open_error(engine.descriptors.open_named_snapshot(flags, bytes, path))
}

// Map a descriptor-open failure onto the guest errno it represents. An
// unsupported flag combination is a host error, never a silent errno.
fn open_error(result: Result<i32, OpenError>) -> Result<Result<i32, u32>, Error> {
    match result {
        Ok(fd) => Ok(Ok(fd)),
        Err(OpenError::Limit) => Ok(Err(24)),
        Err(OpenError::Memory) => Ok(Err(12)),
        Err(OpenError::Errno(errno)) => Ok(Err(errno)),
        Err(OpenError::UnsupportedFlags(flags)) => Err(Error::UnsupportedImport(format!(
            "guest open flags {flags:#x}"
        ))),
    }
}

/// Android 16 IoUtils.java:328–337. Attempt `O_RDONLY` and close the resulting
/// descriptor. The input excludes the C terminator. Neither operation changes
/// guest registers or the calling thread's libc errno.
pub(crate) fn can_open_read_only(engine: &mut Engine, path: &[u8]) -> Result<bool, Error> {
    match open_path(engine, path, 0)? {
        Ok(fd) => Ok(engine.descriptors.close(fd)),
        Err(_) => Ok(false),
    }
}

fn open_at(engine: &mut Engine, dir: i32, pointer: u64, flags: u32, abi: Abi) -> Result<(), Error> {
    with_path(engine, dir, pointer, abi, |engine, path| {
        match open_path(engine, path, flags)? {
            Ok(fd) => engine.set_ret(fd as u64),
            Err(errno) => abi.failure(engine, errno),
        }
    })
}

fn mkdir_at(engine: &mut Engine, dir: i32, pointer: u64) -> Result<(), Error> {
    // Native mkdir retains the VM's private directory default. Framework
    // operations that also chmod can supply the final mode directly.
    with_path(engine, dir, pointer, Abi::Libc, |engine, path| {
        let end = path
            .iter()
            .rposition(|&byte| byte != b'/')
            .map_or(1, |last| last + 1);
        match mkdir_path(
            engine,
            &path[..end],
            droidvm_fs::Writable::DEFAULT_DIRECTORY_PERMISSIONS,
        )? {
            Ok(()) => engine.set_ret(0),
            Err(errno) => Abi::Libc.failure(engine, errno),
        }
    })
}

pub(crate) fn mkdir_path(
    engine: &Engine,
    path: &[u8],
    permissions: u32,
) -> Result<Result<(), u32>, Error> {
    const ENOENT: u32 = 2;
    const EEXIST: u32 = 17;
    const ENOTDIR: u32 = 20;
    const EROFS: u32 = 30;

    if let Some(node) = engine.mounts.lookup(path) {
        return Ok(Err(match node {
            Ok(_) => EEXIST,
            // Linux filename_create resolves the parent and checks for an
            // existing target before reporting a read-only mount.
            Err(ENOENT) => {
                let parent = path
                    .rsplitn(2, |&byte| byte == b'/')
                    .nth(1)
                    .unwrap_or_default();
                match engine.mounts.lookup(parent) {
                    Some(Ok(droidvm_fs::Mounted::Directory)) => EROFS,
                    Some(Ok(_)) => ENOTDIR,
                    Some(Err(errno)) => errno,
                    None => ENOENT,
                }
            }
            Err(errno) => errno,
        }));
    }

    if let Some(writable) = engine.writable_root(path) {
        if crate::syscall::newfstatat::node(engine, path)?.is_some() {
            return Ok(Err(EEXIST));
        }
        // The flat store can hold preseeded names at any depth. Check each
        // parent component in traversal order before inserting a directory.
        let first_child = writable.root().len() + 1;
        for end in (first_child..path.len()).filter(|&end| path[end] == b'/') {
            let parent = &path[..end];
            if !writable.is_directory(parent) {
                return Ok(Err(if writable.has_file(parent) {
                    ENOTDIR
                } else {
                    ENOENT
                }));
            }
        }
        return Ok(writable.create_directory_with_permissions(path, permissions));
    }
    if engine
        .writable
        .iter()
        .any(|writable| writable.is_root(path))
    {
        return Ok(Err(EEXIST));
    }
    Err(Error::UnsupportedImport(format!(
        "mkdir on an unmodeled guest path: {}",
        String::from_utf8_lossy(path)
    )))
}

pub(crate) fn syscall(engine: &mut Engine, number: u64, base: u32, abi: Abi) -> Result<(), Error> {
    let fd = engine.reg(base)? as i32;
    match number {
        23 => duplicate(engine, fd, abi),
        24 => duplicate_to(
            engine,
            fd,
            engine.reg(base + 1)? as i32,
            Some(engine.reg(base + 2)? as u32),
            abi,
        ),
        25 => fcntl(
            engine,
            fd,
            engine.reg(base + 1)? as u32,
            engine.reg(base + 2)?,
            abi,
        ),
        29 => ioctl(
            engine,
            fd,
            engine.reg(base + 1)? as u32,
            engine.reg(base + 2)?,
            abi,
        ),
        82 | 83 => sync::call(engine, fd, abi),
        46 => match ftruncate(engine, fd, engine.reg(base + 1)? as i64) {
            Ok(()) => engine.set_ret(0),
            Err(errno) => abi.failure(engine, errno),
        },
        48 => access_at(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)? as u32,
            abi,
        ),
        56 => open_at(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)? as u32,
            abi,
        ),
        57 => close_abi(engine, fd, abi),
        62 => seek(
            engine,
            fd,
            engine.reg(base + 1)? as i64,
            engine.reg(base + 2)? as u32,
            abi,
        ),
        65 | 66 => vector::transfer(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)? as u32,
            number == 66,
            abi,
        ),
        67 => read_at(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)?,
            Some(engine.reg(base + 3)?),
            abi,
            entropy,
        ),
        63 => read_abi(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)?,
            abi,
        ),
        64 | 68 => write_at(
            engine,
            fd,
            engine.reg(base + 1)?,
            engine.reg(base + 2)?,
            if number == 68 {
                Some(engine.reg(base + 3)?)
            } else {
                None
            },
            abi,
        ),
        _ => Err(Error::UnsupportedImport("file syscall".into())),
    }
}

pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let number = match name {
        "access" => {
            return access_at(
                engine,
                AT_FDCWD,
                engine.reg(0)?,
                engine.reg(1)? as u32,
                Abi::Libc,
            )
        }
        "faccessat" => {
            // Android 16 bionic/faccessat.cpp rejects nonzero flags before
            // calling the three-argument syscall, which ignores x3.
            if engine.reg(3)? as u32 != 0 {
                return Abi::Libc.failure(engine, 22);
            }
            48
        }
        "open" | "open64" => {
            return open_at(
                engine,
                AT_FDCWD,
                engine.reg(0)?,
                engine.reg(1)? as u32,
                Abi::Libc,
            )
        }
        "unlink" => return unlink::call(engine),
        "readlink" => return crate::syscall::newfstatat::readlink(engine, 0, Abi::Libc),
        "stat" | "lstat" => {
            let pointer = engine.reg(0)?;
            let buffer = engine.reg(1)?;
            let path = engine.read_cstr(pointer)?;
            // An empty path is ENOENT before any lookup, exactly as the kernel
            // reports it.
            if path.is_empty() {
                return Abi::Libc.failure(engine, 2);
            }
            let node =
                crate::syscall::newfstatat::lookup(engine, path.as_bytes(), name == "lstat")?;
            return crate::syscall::stat::publish(engine, node, buffer, Abi::Libc);
        }
        "openat" | "openat64" => 56,
        "mkdir" => return mkdir_at(engine, AT_FDCWD, engine.reg(0)?),
        "mkdirat" => return mkdir_at(engine, engine.reg(0)? as i32, engine.reg(1)?),
        "dup" | "__dup" => 23,
        "dup2" => {
            return duplicate_to(
                engine,
                engine.reg(0)? as i32,
                engine.reg(1)? as i32,
                None,
                Abi::Libc,
            )
        }
        "dup3" => 24,
        "ioctl" => 29,
        "fcntl" => {
            // libc/bionic/fcntl.cpp checks the entire pointer-sized vararg
            // before entering __fcntl. Direct syscall(25, ...) skips this.
            if engine.reg(1)? as u32 == F_SETFD && engine.reg(2)? & !FD_CLOEXEC != 0 {
                return Err(Error::GuestAbort("invalid bionic F_SETFD flags".into()));
            }
            25
        }
        "ftruncate" | "ftruncate64" => 46,
        "fsync" => 82,
        "fdatasync" => 83,
        "lseek" | "lseek64" => 62,
        "pread" | "pread64" => 67,
        // Android 16 bionic libc/SYSCALLS.TXT:109, LP64 aliases.
        "pwrite" | "pwrite64" => 68,
        "close" => 57,
        "read" => 63,
        "write" => 64,
        "readv" => 65,
        "writev" => 66,
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    syscall(engine, number, 0, Abi::Libc)
}

#[cfg(test)]
mod writable_tests {
    use super::*;
    use crate::RegisterARM64;

    fn engine() -> Engine {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data/user/0/example.app/files").unwrap();
        e
    }

    fn path(e: &mut Engine, text: &str) -> u64 {
        let address = e.alloc_data(text.len() as u64 + 1, 1).unwrap();
        e.write(address, text.as_bytes()).unwrap();
        e.write_u32(address + text.len() as u64, 0).unwrap();
        address
    }

    fn open(e: &mut Engine, name: &str, flags: u32) -> u64 {
        let p = path(e, name);
        e.uc.reg_write(RegisterARM64::X0, p).unwrap();
        e.uc.reg_write(RegisterARM64::X1, u64::from(flags)).unwrap();
        e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        call(e, "open").unwrap();
        e.reg(0).unwrap()
    }

    #[test]
    fn create_read_write_and_truncate_stay_inside_the_declared_root() {
        let mut e = engine();
        let root = "/data/user/0/example.app/files";
        // A missing file without O_CREAT is ENOENT.
        assert_eq!(open(&mut e, &format!("{root}/state"), 0), u64::MAX);

        let fd = open(&mut e, &format!("{root}/state"), 0x42) as i32;
        assert!(fd >= 3);
        let buffer = e.alloc_data(16, 8).unwrap();
        e.write(buffer, b"hello").unwrap();
        crate::files::write(&mut e, fd, buffer, 5).unwrap();
        assert_eq!(e.reg(0).unwrap(), 5);

        // The bytes are readable back through a fresh open.
        let second = open(&mut e, &format!("{root}/state"), 0) as i32;
        let out = e.alloc_data(16, 8).unwrap();
        crate::files::read(&mut e, second, out, 16).unwrap();
        assert_eq!(e.reg(0).unwrap(), 5);
        assert_eq!(e.read(out, 5).unwrap(), b"hello");

        // The caller can read the bytes back to the host.
        assert_eq!(
            e.writable_file_bytes(&format!("{root}/state")).unwrap(),
            b"hello".to_vec()
        );
    }

    #[test]
    fn paths_outside_every_declared_root_stay_unmodeled() {
        let mut e = engine();
        for name in ["/data/local/tmp/x", "/etc/passwd", "/data/user/0/other/x"] {
            assert!(
                matches!(
                    open_path(&mut e, name.as_bytes(), 0),
                    Err(Error::UnsupportedImport(_))
                ),
                "accepted {name}"
            );
        }
        // A nested path under the root is a real file, created on O_CREAT.
        let nested = open_path(&mut e, b"/data/user/0/example.app/files/a/b", 0x42);
        assert!(matches!(nested, Ok(Ok(fd)) if fd >= 3));
        // Traversal components are still rejected rather than resolved.
        for path in [
            b"/data/user/0/example.app/files/../x".as_slice(),
            b"/data/user/0/example.app/files/./x",
            b"/data/user/0/example.app/files/a/../b",
        ] {
            assert!(
                matches!(
                    open_path(&mut e, path, 0x42),
                    Err(Error::UnsupportedImport(_))
                ),
                "accepted {path:?}"
            );
        }
    }

    #[test]
    fn writable_and_read_only_mounts_reject_overlaps_in_either_order() {
        let mut e = Engine::new().unwrap();
        e.mount_read_only(b"/data/app", []).unwrap();
        e.mount_writable(b"/data/apps").unwrap();
        for path in [b"/data".as_slice(), b"/data/app", b"/data/app/base.apk"] {
            assert!(e.mount_writable(path).is_err());
        }
        for path in [b"/data".as_slice(), b"/data/apps", b"/data/apps/sub"] {
            assert!(e.mount_read_only(path, []).is_err());
        }
        e.mount_writable(b"/data/temp").unwrap();
        e.mount_read_only(b"/data/other", []).unwrap();
    }

    #[test]
    fn overlapping_or_reserved_writable_roots_are_rejected() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data/files").unwrap();
        for root in [
            b"/data/files".as_slice(),
            b"/data/files/sub",
            b"/data",
            b"/dev",
            b"/proc/self",
            b"/sys/fs",
            b"relative",
        ] {
            assert!(
                e.mount_writable(root).is_err(),
                "accepted {:?}",
                String::from_utf8_lossy(root)
            );
        }
        e.mount_writable(b"/data/other").unwrap();
    }

    #[test]
    fn append_writes_at_the_current_end_and_a_second_open_sees_them() {
        let mut e = engine();
        let root = "/data/user/0/example.app/files";
        let fd = open(&mut e, &format!("{root}/log"), 0x42) as i32;
        let buffer = e.alloc_data(8, 8).unwrap();
        e.write(buffer, b"ab").unwrap();
        crate::files::write(&mut e, fd, buffer, 2).unwrap();
        e.descriptors.close(fd);

        // O_APPEND (0x400) plus O_WRONLY|O_CREAT (0x41).
        let fd = open(&mut e, &format!("{root}/log"), 0x441) as i32;
        e.write(buffer, b"cd").unwrap();
        crate::files::write(&mut e, fd, buffer, 2).unwrap();
        assert_eq!(
            e.writable_file_bytes(&format!("{root}/log")).unwrap(),
            b"abcd".to_vec()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clocks, Module, RegisterARM64};
    use unicorn_engine::unicorn_const::Prot;
    fn invoke(engine: &mut Engine, name: &str, args: &[u64]) -> Result<u64, Error> {
        for (i, &value) in args.iter().enumerate() {
            engine.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
        }
        call(engine, name)?;
        engine.reg(0)
    }
    fn path(engine: &mut Engine, bytes: &[u8]) -> u64 {
        let address = engine.alloc_data(bytes.len() as u64, 8).unwrap();
        engine.write(address, bytes).unwrap();
        address
    }
    #[test]
    fn proc_meminfo_snapshots() {
        let mut e = Engine::new().unwrap();
        let p = path(&mut e, b"/proc/meminfo\0");
        let buf = e.alloc_data(256, 8).unwrap();
        assert!(invoke(&mut e, "open", &[p, 0]).is_err());
        e.configure_memory(12_345_678, 3_456_789).unwrap();
        let expected = b"MemTotal:       12345678 kB\nMemAvailable:    3456789 kB\n";
        let size = expected.len() as u64;
        assert_eq!(invoke(&mut e, "stat", &[p, buf]).unwrap(), 0);
        assert_eq!(e.read(buf + 16, 4).unwrap(), 0o100_600_u32.to_le_bytes());
        assert_eq!(e.read(buf + 48, 8).unwrap(), size.to_le_bytes());
        let fd = invoke(&mut e, "open", &[p, 0]).unwrap();
        assert_eq!(invoke(&mut e, "read", &[fd, buf, 7]).unwrap(), 7);
        e.configure_memory(8192, 0).unwrap();
        for (total, available) in [(-1, 0), (0, 0), (8, -1), (8, 9)] {
            assert!(e.configure_memory(total, available).is_err());
        }
        assert_eq!(
            invoke(&mut e, "read", &[fd, buf + 7, 128]).unwrap(),
            size - 7
        );
        assert_eq!(e.read(buf, expected.len()).unwrap(), expected);
        assert_eq!(invoke(&mut e, "read", &[fd, buf, 1]).unwrap(), 0);
        assert_eq!(invoke(&mut e, "lseek", &[fd, 3, 0]).unwrap(), 3);
        assert_eq!(invoke(&mut e, "read", &[fd, buf, 128]).unwrap(), size - 3);
        assert_eq!(e.read(buf, expected.len() - 3).unwrap(), &expected[3..]);
        let new = invoke(&mut e, "open", &[p, 0]).unwrap();
        let updated = b"MemTotal:           8192 kB\nMemAvailable:          0 kB\n";
        assert_eq!(
            invoke(&mut e, "read", &[new, buf, 128]).unwrap(),
            updated.len() as u64
        );
        assert_eq!(e.read(buf, updated.len()).unwrap(), updated);
    }

    #[test]
    fn proc_self_snapshots_are_readable_through_libc() {
        let mut e = Engine::new().unwrap();
        let buf = e.alloc_data(32, 8).unwrap();
        for leaf in ["maps", "smaps", "mountinfo"] {
            let name = format!("/proc/self/{leaf}");
            e.configure_guest_proc_file(name.as_bytes(), leaf.as_bytes())
                .unwrap();
            let p = path(&mut e, format!("{name}\0").as_bytes());
            let fd = invoke(&mut e, "open", &[p, 0]).unwrap();
            assert_eq!(invoke(&mut e, "read", &[fd, buf, 1]).unwrap(), 1);
            assert_eq!(
                invoke(&mut e, "read", &[fd, buf + 1, 31]).unwrap(),
                leaf.len() as u64 - 1
            );
            assert_eq!(e.read(buf, leaf.len()).unwrap(), leaf.as_bytes());
            assert_eq!(invoke(&mut e, "read", &[fd, buf, 1]).unwrap(), 0);
            assert_eq!(invoke(&mut e, "close", &[fd]).unwrap(), 0);
        }
    }

    #[test]
    fn proc_mounts_follow_guest_roots_and_snapshot_offsets() {
        let mut e = Engine::new().unwrap();
        let buf = e.alloc_data(1024, 8).unwrap();
        let p = path(&mut e, b"/proc/mounts\0");
        let old = invoke(&mut e, "open", &[p, 0]).unwrap();
        e.mount_read_only(b"/guest dir", [(b"x".to_vec(), std::sync::Arc::from([]))])
            .unwrap();
        e.mount_writable(b"/data").unwrap();
        let fixed = b"tmpfs /dev tmpfs ro 0 0\nproc /proc proc ro 0 0\nsysfs /sys sysfs ro 0 0\n";
        assert_eq!(
            invoke(&mut e, "read", &[old, buf, 1024]).unwrap(),
            fixed.len() as u64
        );
        assert_eq!(e.read(buf, fixed.len()).unwrap(), fixed);
        let mut expected = fixed.to_vec();
        expected.extend_from_slice(b"none /guest\\040dir none ro 0 0\nnone /data tmpfs rw 0 0\n");
        let alias = path(&mut e, b"/proc/self/mounts\0");
        for name in [p, alias] {
            assert_eq!(invoke(&mut e, "stat", &[name, buf]).unwrap(), 0);
            assert_eq!(e.read(buf + 16, 4).unwrap(), 0o100_600_u32.to_le_bytes());
            let size = expected.len() as u64;
            assert_eq!(e.read(buf + 48, 8).unwrap(), size.to_le_bytes());
            let fd = invoke(&mut e, "open", &[name, 0]).unwrap();
            assert_eq!(invoke(&mut e, "read", &[fd, buf, 7]).unwrap(), 7);
            assert_eq!(
                invoke(&mut e, "read", &[fd, buf + 7, 512]).unwrap(),
                size - 7
            );
            assert_eq!(e.read(buf, expected.len()).unwrap(), expected);
            assert_eq!(invoke(&mut e, "read", &[fd, buf, 1]).unwrap(), 0);
            assert_eq!(invoke(&mut e, "lseek", &[fd, 3, 0]).unwrap(), 3);
            assert_eq!(invoke(&mut e, "read", &[fd, buf, 4]).unwrap(), 4);
            assert_eq!(e.read(buf, 4).unwrap(), &expected[3..7]);
        }
    }

    #[test]
    fn proc_fd_stat_and_link_bytes_follow_live_descriptions() {
        let mut e = Engine::new().unwrap();
        let b = e.alloc_data(128, 8).unwrap();
        assert_eq!(
            e.descriptors
                .open_named_regular(0, (&b"abcd"[..]).into(), b"/file"),
            Ok(3)
        );
        assert_eq!(e.descriptors.open_fd_directory(0), Ok(4));
        assert_eq!(e.descriptors.open_null(0), Ok(5));
        assert_eq!(e.descriptors.open_urandom(0), Ok(6));
        for (fd, mode, size) in [
            (0, 0o010_000_u32, 0_u64),
            (3, 0o100_600, 4),
            (4, 0o040_700, 0),
            (5, 0o020_000, 0),
            (6, 0o020_000, 0),
        ] {
            let p = path(&mut e, format!("/proc/self/fd/{fd}\0").as_bytes());
            assert_eq!(invoke(&mut e, "stat", &[p, b]).unwrap(), 0);
            assert_eq!(e.read(b + 16, 4).unwrap(), mode.to_le_bytes());
            assert_eq!(e.read(b + 48, 8).unwrap(), size.to_le_bytes());
        }
        let p = path(&mut e, b"/proc/self/fd/3\0");
        assert_eq!(invoke(&mut e, "lstat", &[p, b]).unwrap(), 0);
        assert_eq!(e.read(b + 16, 4).unwrap(), 0o120_777_u32.to_le_bytes());
        assert_eq!(e.read(b + 48, 8).unwrap(), 5_u64.to_le_bytes());
        for n in [3, 5, 9] {
            e.write(b, &[255; 10]).unwrap();
            let len = n.min(5);
            assert_eq!(invoke(&mut e, "readlink", &[p, b, n]).unwrap(), len);
            assert_eq!(e.read(b, len as usize).unwrap(), b"/file"[..len as usize]);
            assert_eq!(e.read(b + len, 1).unwrap(), [255]);
        }
    }

    #[test]
    fn proc_fd_errors_do_not_write() {
        let mut e = Engine::new().unwrap();
        let b = e.alloc_data(128, 8).unwrap();
        e.write(b, &[255; 128]).unwrap();
        assert!(e.descriptors.close(1));
        for name in ["1", "99", "00", "+0", "-1", "x", "2147483648"] {
            let p = path(&mut e, format!("/proc/self/fd/{name}\0").as_bytes());
            for op in ["stat", "lstat", "readlink"] {
                assert_eq!(invoke(&mut e, op, &[p, b, 8]).unwrap(), u64::MAX);
                assert_eq!(test_support::errno(&e), 2);
            }
        }
        let p = path(&mut e, b"/dev/null\0");
        assert_eq!(invoke(&mut e, "readlink", &[p, b, 8]).unwrap(), u64::MAX);
        assert_eq!(test_support::errno(&e), 22);
        assert_eq!(e.read(b, 128).unwrap(), [255; 128]);
    }

    #[test]
    fn mkdir_creates_nested_directories_reported_by_stat() {
        assert!(supports("mkdir"));
        assert!(supports("mkdirat"));
        let mut engine = Engine::new().unwrap();
        engine.mount_writable(b"/sdcard").unwrap();
        clocks::set_errno(&mut engine, 71).unwrap();

        let android = path(&mut engine, b"/sdcard/Android/\0");
        assert_eq!(invoke(&mut engine, "mkdir", &[android, 0o755]).unwrap(), 0);

        let child = path(&mut engine, b"/sdcard/Android/data\0");
        // An absolute path ignores dirfd, even when it is invalid.
        assert_eq!(
            invoke(&mut engine, "mkdirat", &[u64::MAX, child, 0]).unwrap(),
            0
        );
        assert_eq!(test_support::errno(&engine), 71);

        let buffer = engine.alloc_data(128, 8).unwrap();
        assert_eq!(invoke(&mut engine, "stat", &[child, buffer]).unwrap(), 0);
        assert_eq!(
            engine.read(buffer + 0x10, 4).unwrap(),
            0o40700_u32.to_le_bytes()
        );

        let android = path(&mut engine, b"/sdcard/Android\0");
        assert_eq!(
            invoke(&mut engine, "mkdir", &[android, 0]).unwrap(),
            u64::MAX
        );
        assert_eq!(test_support::errno(&engine), 17);
    }

    #[test]
    fn mkdir_reports_lookup_and_read_only_errors() {
        let mut engine = Engine::new().unwrap();
        engine.mount_writable(b"/sdcard/Android").unwrap();
        engine
            .seed_writable_file("/sdcard/Android/file", b"")
            .unwrap();
        engine
            .mount_read_only(b"/system", [(b"file".to_vec(), std::sync::Arc::from([]))])
            .unwrap();
        for (name, errno) in [
            (b"/sdcard/Android/\0".as_slice(), 17),
            (b"/sdcard/Android/file/\0", 17),
            (b"/sdcard/Android/file/deeper/child\0", 20),
            (b"/sdcard/Android/missing/child\0", 2),
            (b"/system/new/\0", 30),
            (b"/system/file\0", 17),
            (b"/system/file/child\0", 20),
            (b"/system/missing/child\0", 2),
            (b"\0", 2),
        ] {
            let pointer = path(&mut engine, name);
            assert_eq!(
                invoke(&mut engine, "mkdir", &[pointer, 0]).unwrap(),
                u64::MAX
            );
            assert_eq!(test_support::errno(&engine), errno, "{name:?}");
        }
        let unmodeled = path(&mut engine, b"/unmodeled/child\0");
        assert!(matches!(
            invoke(&mut engine, "mkdir", &[unmodeled, 0]),
            Err(Error::UnsupportedImport(_))
        ));
        assert_eq!(test_support::errno(&engine), 2);
    }

    #[test]
    fn mkdirat_validates_the_descriptor_for_relative_paths() {
        let mut engine = Engine::new().unwrap();
        let pointer = path(&mut engine, b"child\0");
        let fd = engine.descriptors.open_null(0).unwrap() as u64;
        for (dir, errno) in [(u64::MAX, 9), (fd, 20)] {
            assert_eq!(
                invoke(&mut engine, "mkdirat", &[dir, pointer, 0]).unwrap(),
                u64::MAX
            );
            assert_eq!(test_support::errno(&engine), errno);
        }
        assert!(matches!(
            invoke(&mut engine, "mkdirat", &[AT_FDCWD as u64, pointer, 0]),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn writable_entries_answer_access_and_type_checks_from_the_same_store() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/app").unwrap();
        assert_eq!(access_path(&e, b"/app", 7).unwrap(), Ok(()));
        assert_eq!(access_path(&e, b"/app/db", 0).unwrap(), Err(2));
        assert_eq!(mkdir_path(&e, b"/app/db", 0o500).unwrap(), Ok(()));
        assert_eq!(access_path(&e, b"/app/db", 5).unwrap(), Ok(()));
        assert_eq!(access_path(&e, b"/app/db", 2).unwrap(), Err(13));
        e.seed_writable_file("/app/test", b"data").unwrap();
        assert_eq!(access_path(&e, b"/app/test", 6).unwrap(), Ok(()));
        assert_eq!(access_path(&e, b"/app/test", 1).unwrap(), Err(13));
        assert_eq!(path_kind(&e, b"/app/test/child").unwrap(), Err(20));
        assert!(path_kind(&e, b"/app/../outside").is_err());
    }

    #[test]
    fn byte_path_access_preserves_guest_abi_and_distinguishes_unknown_paths() {
        let mut engine = Engine::new().unwrap();
        engine
            .mount_read_only(b"/guest", [(b"file".to_vec(), std::sync::Arc::from([]))])
            .unwrap();
        engine.set_ret(0x1234).unwrap();
        clocks::set_errno(&mut engine, 71).unwrap();
        for (name, mode, expected) in [
            (b"/guest".as_slice(), 0, Ok(())),
            (b"/guest/./file", 0, Ok(())),
            (b"/dev/null", 0, Ok(())),
            (b"/proc/self/status", 0, Ok(())),
            (b"/guest/file", 2, Err(13)),
            (b"/guest/missing", 0, Err(2)),
            (b"/guest/file/", 0, Err(20)),
            (b"", 0, Err(2)),
            (&[b'x'; PATH_MAX], 0, Err(36)),
            (b"/unknown", 8, Err(22)),
        ] {
            assert_eq!(access_path(&engine, name, mode).unwrap(), expected);
        }
        assert!(matches!(
            access_path(&engine, b"/unknown", 0),
            Err(Error::UnsupportedImport(_))
        ));
        assert_eq!(engine.reg(0).unwrap(), 0x1234);
        assert_eq!(test_support::errno(&engine), 71);
    }
    #[test]
    fn proc_fd_directory_tracks_live_guest_slots() {
        let mut e = Engine::new().unwrap();
        for fd in 0..3 {
            assert!(e.descriptors.close(fd));
        }
        assert!(e.descriptors.fd_names().next().is_none());
        let pointer = path(&mut e, b"/proc/self/fd\0");
        assert_eq!(invoke(&mut e, "open", &[pointer, 0x84000]).unwrap(), 0);
        let table = &mut e.descriptors;
        let dir = table.get(0).unwrap();
        assert!(dir.readable());
        assert_eq!(dir.target, Target::ProcSelfFd);
        let device = table.open_null(0).unwrap();
        assert_eq!(table.duplicate_to(device, 12, false).unwrap(), Some(12));
        assert_eq!(table.fd_names().collect::<Vec<_>>(), ["0", "1", "12"]);
        assert!(table.close(device));
        assert_eq!(table.fd_names().collect::<Vec<_>>(), ["0", "12"]);
    }

    #[test]
    fn real_descriptors_record_flags_close_and_reuse_without_mapping_host_paths() {
        let mut engine = Engine::new().unwrap();
        let pointer = path(&mut engine, b"/dev/urandom\0");
        assert_eq!(invoke(&mut engine, "open", &[pointer, 0]).unwrap(), 3);
        assert_eq!(
            invoke(&mut engine, "open", &[pointer, 0x8_0800]).unwrap(),
            4
        );
        assert_eq!(engine.descriptors.get(4).unwrap().flags, 0x8_0800);
        assert_eq!(invoke(&mut engine, "close", &[3]).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "close", &[3]).unwrap(), u64::MAX);
        assert_eq!(invoke(&mut engine, "open", &[pointer, 0]).unwrap(), 3);
        let unknown = path(&mut engine, b"/etc/passwd\0");
        assert!(matches!(
            invoke(&mut engine, "open", &[unknown, 0]),
            Err(Error::UnsupportedImport(_))
        ));
        assert!(matches!(
            invoke(&mut engine, "open", &[pointer, 0x100]),
            Err(Error::UnsupportedImport(_))
        ));
        assert_eq!(invoke(&mut engine, "open", &[pointer, 0]).unwrap(), 5);
    }
    #[test]
    fn urandom_read_writes_source_bytes_preserves_canaries_and_errno() {
        let mut engine = Engine::new().unwrap();
        let fd = engine.descriptors.open_urandom(0).unwrap();
        let buffer = engine.alloc_data(32, 8).unwrap();
        engine.write(buffer, &[0xcc; 32]).unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();
        read_from(&mut engine, fd, buffer + 4, 16, Abi::Libc, |bytes| {
            bytes.fill(0x5a);
            Ok(())
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), 16);
        assert_eq!(engine.read(buffer, 4).unwrap(), [0xcc; 4]);
        assert_eq!(engine.read(buffer + 4, 16).unwrap(), [0x5a; 16]);
        assert_eq!(engine.read(buffer + 20, 12).unwrap(), [0xcc; 12]);
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
        assert!(read_from(&mut engine, fd, buffer, 4, Abi::Libc, |_| Err(
            Error::GuestAbort("entropy unavailable".into())
        ))
        .is_err());
        assert_eq!(engine.read(buffer, 4).unwrap(), [0xcc; 4]);
    }
    #[test]
    fn zero_bad_and_partial_buffers_have_kernel_style_read_results() {
        let mut engine = Engine::new().unwrap();
        let fd = engine.descriptors.open_urandom(0).unwrap();
        read_from(&mut engine, fd, 0, 0, Abi::Libc, |_| {
            panic!("zero request consumes no entropy")
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), 0);
        read_from(&mut engine, fd, 17, 4, Abi::Libc, |_| {
            panic!("invalid buffer consumes no entropy")
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        clocks::set_errno(&mut engine, 77).unwrap();
        let mut calls = 0;
        read_from(
            &mut engine,
            fd,
            page + crate::PAGE - 3,
            8,
            Abi::Libc,
            |bytes| {
                calls += 1;
                bytes.fill(0x5a);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), 3);
        assert_eq!(calls, 1);
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
        assert_eq!(engine.read(page + crate::PAGE - 3, 3).unwrap(), [0x5a; 3]);
        close(&mut engine, fd).unwrap();
        read_from(&mut engine, fd, 0, 0, Abi::Libc, |_| {
            panic!("closed fd consumes no entropy")
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
    }
    #[test]
    fn access_limits_and_bad_open_paths_do_not_publish_descriptors() {
        let mut engine = Engine::new().unwrap();
        engine.descriptors = droidvm_fs::Descriptors::new(3);
        let pointer = path(&mut engine, b"/dev/urandom\0");
        assert_eq!(
            invoke(&mut engine, "open", &[pointer, 0]).unwrap(),
            u64::MAX
        );
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 24_u32.to_le_bytes());
        assert_eq!(invoke(&mut engine, "open", &[0, 0]).unwrap(), u64::MAX);
        assert_eq!(engine.read(errno, 4).unwrap(), 14_u32.to_le_bytes());
        let long = path(&mut engine, &[b'x'; 4096]);
        assert_eq!(invoke(&mut engine, "open", &[long, 0]).unwrap(), u64::MAX);
        assert_eq!(engine.read(errno, 4).unwrap(), 36_u32.to_le_bytes());
        close(&mut engine, 0).unwrap();
        let fd = engine.descriptors.open_urandom(1).unwrap();
        assert_eq!(fd, 0);
        read_from(&mut engine, fd, 0, 0, Abi::Libc, |_| {
            panic!("write-only fd consumes no entropy")
        })
        .unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
        assert!(write(&mut engine, fd, pointer, 1).is_err());
        close(&mut engine, fd).unwrap();
        let fd = engine.descriptors.open_urandom(0).unwrap();
        write(&mut engine, fd, pointer, 1).unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::MAX);
    }
    #[test]
    fn real_arm64_open_read_close_use_the_same_descriptor_and_actual_os_entropy() {
        let mut engine = Engine::new().unwrap();
        let pointer = path(&mut engine, b"/dev/urandom\0");
        let buffer = engine.alloc_data(40, 8).unwrap();
        engine.write(buffer, &[0xcc; 40]).unwrap();
        for (register, name) in [
            (RegisterARM64::X20, "open"),
            (RegisterARM64::X21, "read"),
            (RegisterARM64::X22, "close"),
        ] {
            let function = engine.import_stub(name).unwrap();
            engine.uc.reg_write(register, function).unwrap();
        }
        engine.uc.reg_write(RegisterARM64::X23, pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X24, buffer + 4).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xaa17_03e0,
            0xaa1f_03e1,
            0xd63f_0280,
            0xaa00_03f9,
            0xaa18_03e1,
            0xd280_0402,
            0xd63f_02a0,
            0xaa00_03fa,
            0xaa19_03e0,
            0xd63f_02c0,
            0xaa00_03fb,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "files.so".into(),
                base,
                size: 64,
            })
            .unwrap();
        assert_eq!(engine.uc.reg_read(RegisterARM64::X25).unwrap(), 3);
        assert_eq!(engine.uc.reg_read(RegisterARM64::X26).unwrap(), 32);
        assert_eq!(engine.uc.reg_read(RegisterARM64::X27).unwrap(), 0);
        assert!(engine.descriptors.get(3).is_none());
        assert_ne!(engine.read(buffer + 4, 32).unwrap(), [0xcc; 32]);
        assert_eq!(engine.read(buffer, 4).unwrap(), [0xcc; 4]);
        assert_eq!(engine.read(buffer + 36, 4).unwrap(), [0xcc; 4]);
    }
}

#[cfg(test)]
mod abi_tests;

#[cfg(test)]
mod proc_tests;
