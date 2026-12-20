//! Android 16 `newfstatat(2)` path resolution.
//!
//! Linux `fs/stat.c` `vfs_fstatat` only short-circuits to `vfs_fstat` when
//! `flags == AT_EMPTY_PATH` and the path is empty. Otherwise it calls
//! `getname_statx_lookup_flags`, which sets `LOOKUP_EMPTY` only when
//! `AT_EMPTY_PATH` is present. `fs/namei.c` `getname_flags` then rejects an
//! empty path with `ENOENT` before any lookup happens.
//!
//! A non-empty path is resolved against the modeled VFS; `super::stat` then
//! writes the record for the node it finds.
use crate::{Engine, Error};

/// `include/uapi/linux/fcntl.h`.
pub(crate) const AT_SYMLINK_NOFOLLOW: u32 = 0x100;
const AT_EMPTY_PATH: u32 = 0x1000;
const AT_NO_AUTOMOUNT: u32 = 0x800;
/// Every flag `newfstatat` accepts. Anything else is `EINVAL`.
const KNOWN_FLAGS: u32 = AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH | AT_NO_AUTOMOUNT;
const EINVAL: u32 = 22;
const ENOENT: u32 = 2;

/// Resolve the path argument of `newfstatat` and report what the kernel would
/// do before writing a record.
pub(crate) fn resolve(
    engine: &mut Engine,
    dir: i32,
    pointer: u64,
    flags: u32,
) -> Result<Resolution, Error> {
    if flags & !KNOWN_FLAGS != 0 {
        return Ok(Resolution::Errno(EINVAL));
    }
    let path = engine.read_cstr(pointer)?;
    // fs/stat.c: only the exact AT_EMPTY_PATH flag with an empty path becomes
    // an fstat on the descriptor.
    if flags == AT_EMPTY_PATH && path.is_empty() {
        return Ok(Resolution::Descriptor(dir));
    }
    if path.is_empty() {
        // getname_statx_lookup_flags did not set LOOKUP_EMPTY.
        return Ok(Resolution::Errno(ENOENT));
    }
    // A non-empty path is resolved against the modeled VFS. Only a path the
    // VM models is answered; anything else stays an explicit failure rather
    // than publishing a record with invented attributes.
    Ok(Resolution::Path(path.into_bytes()))
}

/// Classify one resolved guest path against the modeled VFS.
///
/// A declared writable root answers for itself and for its own entries. A
/// read-only mount answers for its published entries. Every other path is
/// unmodeled and fails explicitly: it never yields an empty record.
pub(crate) fn node(engine: &Engine, path: &[u8]) -> Result<Option<super::stat::Node>, Error> {
    lookup(engine, path, false)
}

// Linux procfs name_to_int rejects signs and redundant leading zeroes.
fn descriptor(engine: &Engine, name: &[u8]) -> Option<(i32, droidvm_fs::Target)> {
    if !name.iter().all(u8::is_ascii_digit) || (name.len() > 1 && name[0] == b'0') {
        return None;
    }
    let fd = std::str::from_utf8(name).ok()?.parse().ok()?;
    Some((fd, engine.descriptors.get(fd)?.target))
}

fn link_text(engine: &Engine, fd: i32) -> Result<Vec<u8>, Error> {
    engine
        .descriptors
        .link_target_owned(fd)
        .ok_or_else(|| Error::UnsupportedImport(format!("no guest path for fd {fd}")))
}

pub(crate) fn readlink(engine: &mut Engine, base: u32, abi: super::Abi) -> Result<(), Error> {
    let pointer = engine.reg(base)?;
    let buffer = engine.reg(base + 1)?;
    let count = engine.reg(base + 2)? as i32;
    if count <= 0 {
        return abi.failure(engine, EINVAL);
    }
    let path = engine.read_cstr(pointer)?;
    let Some(name) = path.as_bytes().strip_prefix(b"/proc/self/fd/") else {
        let errno = if path.is_empty() || node(engine, path.as_bytes())?.is_none() {
            ENOENT
        } else {
            EINVAL
        };
        return abi.failure(engine, errno);
    };
    let Some((fd, _)) = descriptor(engine, name) else {
        return abi.failure(engine, ENOENT);
    };
    let target = link_text(engine, fd)?;
    let bytes = &target[..target.len().min(count as usize)];
    crate::libc_memory::write(engine, buffer, bytes)?;
    engine.set_ret(bytes.len() as u64)
}

fn snapshot_node(engine: &Engine, fd: i32) -> Result<super::stat::Node, Error> {
    use super::stat::Node;
    let size = engine
        .descriptors
        .snapshot_at(fd, 0)
        .map(<[u8]>::len)
        .ok_or_else(|| Error::UnsupportedImport(format!("unknown size for fd {fd}")))?;
    Ok(
        if engine
            .descriptors
            .link_target(fd)
            .is_some_and(crate::files::procfs::snapshot_path)
        {
            Node::Regular {
                size: size as u64,
                permissions: 0o400,
            }
        } else {
            Node::regular(size as u64)
        },
    )
}

pub(crate) fn lookup(
    engine: &Engine,
    path: &[u8],
    nofollow: bool,
) -> Result<Option<super::stat::Node>, Error> {
    use super::stat::Node;
    use droidvm_fs::Target;
    if crate::files::procfs::snapshot_path(path) {
        if engine.absent_paths.iter().any(|p| p == path) {
            return Ok(None);
        }
        return Ok(Some(Node::Regular {
            size: engine.guest_proc_file(path)?.len() as u64,
            permissions: 0o400,
        }));
    }
    if let Some(data) = engine.properties.cpu_node(path)? {
        return Ok(Some(Node::regular(data.len() as u64)));
    }
    if let Some(name) = path.strip_prefix(b"/proc/self/fd/") {
        let Some((fd, target)) = descriptor(engine, name) else {
            return Ok(None);
        };
        if nofollow {
            return Ok(Some(Node::Link {
                size: link_text(engine, fd)?.len() as u64,
            }));
        }
        let node = match target {
            Target::Standard(_) => Node::Pipe,
            Target::Null | Target::Urandom => Node::Character,
            Target::ProcSelfFd => Node::DEFAULT_DIRECTORY,
            Target::Writable => {
                let (size, permissions) =
                    engine.descriptors.writable_metadata(fd).ok_or_else(|| {
                        Error::UnsupportedImport(format!("missing writable metadata for fd {fd}"))
                    })?;
                Node::Regular {
                    size: size as u64,
                    permissions,
                }
            }
            Target::Regular | Target::Snapshot => snapshot_node(engine, fd)?,
        };
        return Ok(Some(node));
    }
    match path {
        b"/proc/meminfo" => {
            return Ok(Some(Node::regular(
                crate::files::procfs::meminfo(engine)?.len() as u64,
            )));
        }
        b"/proc/mounts" | b"/proc/self/mounts" => {
            return Ok(Some(Node::regular(
                crate::files::procfs::mounts(engine).len() as u64,
            )));
        }
        b"/proc/self/fd" => return Ok(Some(Node::DEFAULT_DIRECTORY)),
        b"/dev/null" | b"/dev/urandom" => return Ok(Some(Node::Character)),
        _ => (),
    }
    // A declared writable root answers for itself and for its own entries.
    // `writable_root` only matches a direct child, so the root itself is
    // looked up separately.
    if let Some(writable) = engine
        .writable
        .iter()
        .find(|writable| writable.contains(path))
    {
        if let Some(permissions) = writable.directory_permissions(path) {
            return Ok(Some(super::stat::Node::Directory { permissions }));
        }
        return Ok(writable
            .file_metadata(path)
            .map(|(size, permissions)| Node::Regular {
                size: size as u64,
                permissions,
            }));
    }
    match engine.mounts.lookup(path) {
        Some(Ok(droidvm_fs::Mounted::Directory)) => Ok(Some(super::stat::Node::DEFAULT_DIRECTORY)),
        Some(Ok(droidvm_fs::Mounted::File(bytes))) => {
            Ok(Some(super::stat::Node::regular(bytes.len() as u64)))
        }
        Some(Ok(droidvm_fs::Mounted::Lazy(_))) => Err(Error::UnsupportedImport(
            "stat on an unread lazy guest file".into(),
        )),
        // A complete directory reports an absent child with an errno.
        Some(Err(ENOENT)) => Ok(None),
        Some(Err(errno)) => Err(Error::UnsupportedImport(format!(
            "stat on a guest path that cannot be traversed: errno {errno}"
        ))),
        // The path is part of the report: an unmodeled path is an engine gap,
        // and the caller has to be able to see which path asked for it.
        None => Err(Error::UnsupportedImport(format!(
            "stat on an unmodeled guest path: {}",
            String::from_utf8_lossy(path)
        ))),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Resolution {
    /// An empty path with `AT_EMPTY_PATH`: stat the descriptor itself. The
    /// descriptor number is reported back so a caller can report which one.
    Descriptor(#[allow(dead_code)] i32),
    /// The kernel reports this errno before touching the output buffer.
    Errno(u32),
    /// A non-empty path resolved against the modeled VFS. The bytes exclude
    /// the NUL terminator.
    Path(Vec<u8>),
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn check_cpu(e: &mut Engine, name: &str, expected: &str) {
        let name = format!("/sys/devices/system/cpu/{name}");
        let file = name.as_bytes();
        assert_eq!(crate::files::access_path(e, file, 0).unwrap(), Ok(()));
        assert!(
            matches!(node(e,file).unwrap(),Some(super::super::stat::Node::Regular{size,..}) if size==expected.len() as u64)
        );
        let fd = crate::files::open_path(e, file, 0).unwrap().unwrap();
        let buf = e.alloc_data(32, 1).unwrap();
        crate::files::read(e, fd, buf, 32).unwrap();
        assert_eq!(e.reg(0).unwrap(), expected.len() as u64);
        assert_eq!(e.read(buf, expected.len()).unwrap(), expected.as_bytes());
    }

    #[test]
    fn cpu_sysfs_tracks_profile_and_overrides() {
        let mut e = Engine::new().unwrap();
        e.properties = crate::properties::Store::device_fixture();
        for name in ["possible", "present", "online"] {
            check_cpu(&mut e, name, "0-7\n");
        }
        for id in 0..8 {
            for (field, value) in [
                ("cpuinfo_max_freq", "2400000\n"),
                ("cpuinfo_min_freq", "300000\n"),
                ("scaling_cur_freq", "300000\n"),
            ] {
                check_cpu(&mut e, &format!("cpu{id}/cpufreq/{field}"), value);
            }
            check_cpu(
                &mut e,
                &format!("cpu{id}/topology/core_id"),
                &format!("{id}\n"),
            );
        }
        e.configure_cpu_frequencies(123, 456).unwrap();
        assert!(e.configure_cpu_frequencies(456, 123).is_err());
        check_cpu(&mut e, "cpu0/cpufreq/scaling_cur_freq", "123\n");
        check_cpu(&mut e, "cpu7/cpufreq/cpuinfo_max_freq", "456\n");
        for suffix in [
            "cpu8/cpufreq/cpuinfo_min_freq",
            "cpu00/topology/core_id",
            "cpu0/cpufreq/unknown",
        ] {
            let name = format!("/sys/devices/system/cpu/{suffix}");
            let file = name.as_bytes();
            assert!(matches!(
                crate::files::access_path(&e, file, 0),
                Err(Error::UnsupportedImport(_))
            ));
            assert!(matches!(node(&e, file), Err(Error::UnsupportedImport(_))));
            assert!(matches!(
                crate::files::open_path(&mut e, file, 0),
                Err(Error::UnsupportedImport(_))
            ));
        }
    }

    fn path(engine: &mut Engine, text: &str) -> u64 {
        let address = engine.alloc_data(text.len() as u64 + 1, 1).unwrap();
        engine.write(address, text.as_bytes()).unwrap();
        engine.write_u32(address + text.len() as u64, 0).unwrap();
        address
    }

    fn check_link(e: &mut Engine, fd: i32, expected: &[u8], size: u64) {
        use super::super::stat::Node;
        let name = format!("/proc/self/fd/{fd}");
        assert_eq!(
            lookup(e, name.as_bytes(), false).unwrap(),
            Some(Node::regular(size))
        );
        assert_eq!(
            lookup(e, name.as_bytes(), true).unwrap(),
            Some(Node::Link {
                size: expected.len() as u64
            })
        );
        let pointer = path(e, &name);
        let buffer = e.alloc_data(128, 8).unwrap();
        for limit in [3, 128] {
            e.write(buffer, &[0xff; 128]).unwrap();
            e.uc.reg_write(RegisterARM64::X0, (-100_i64) as u64)
                .unwrap();
            e.uc.reg_write(RegisterARM64::X1, pointer).unwrap();
            e.uc.reg_write(RegisterARM64::X2, buffer).unwrap();
            e.uc.reg_write(RegisterARM64::X3, limit).unwrap();
            super::super::dispatch(e, 78, 0, super::super::Abi::Raw, 0).unwrap();
            let n = expected.len().min(limit as usize);
            assert_eq!(e.reg(0).unwrap(), n as u64);
            assert_eq!(e.read(buffer, n).unwrap(), &expected[..n]);
            assert_eq!(e.read(buffer + n as u64, 1).unwrap(), [0xff]);
        }
    }

    #[test]
    fn proc_links_track_writable_names_while_following_the_open_file() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data/files").unwrap();
        let src = b"/data/files/current";
        let dest = b"/data/files/old";
        let root = e.writable_root(src).unwrap().clone();
        root.create(src, b"abcd".to_vec()).unwrap();
        root.create(dest, b"ab".to_vec()).unwrap();
        let file = crate::files::open_path(&mut e, src, 0).unwrap().unwrap();
        let old = crate::files::open_path(&mut e, dest, 0).unwrap().unwrap();
        check_link(&mut e, file, src, 4);
        root.rename(src, dest).unwrap();
        check_link(&mut e, file, dest, 4);
        check_link(&mut e, old, b"/data/files/old (deleted)", 2);
        root.unlink(dest).unwrap();
        root.create(dest, b"replacement".to_vec()).unwrap();
        check_link(&mut e, file, b"/data/files/old (deleted)", 4);
        let current = crate::files::open_path(&mut e, dest, 0).unwrap().unwrap();
        check_link(&mut e, current, dest, 11);
    }

    #[test]
    fn an_empty_path_without_at_empty_path_is_enoent() {
        let mut e = Engine::new().unwrap();
        // The guest's own flags: AT_SYMLINK_NOFOLLOW only.
        let pointer = path(&mut e, "");
        assert!(matches!(
            resolve(&mut e, -100, pointer, AT_SYMLINK_NOFOLLOW),
            Ok(Resolution::Errno(ENOENT))
        ));
        // No flags at all is the same case.
        assert!(matches!(
            resolve(&mut e, -100, pointer, 0),
            Ok(Resolution::Errno(ENOENT))
        ));
    }

    #[test]
    fn the_exact_at_empty_path_flag_selects_the_descriptor() {
        let mut e = Engine::new().unwrap();
        let pointer = path(&mut e, "");
        assert!(matches!(
            resolve(&mut e, 7, pointer, AT_EMPTY_PATH),
            Ok(Resolution::Descriptor(7))
        ));
        // AT_EMPTY_PATH combined with another flag does not short-circuit;
        // vfs_fstatat only tests for equality with AT_EMPTY_PATH.
        assert!(matches!(
            resolve(&mut e, 7, pointer, AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW),
            Ok(Resolution::Errno(ENOENT))
        ));
    }

    #[test]
    fn an_unknown_flag_is_einval_before_reading_the_path() {
        let mut e = Engine::new().unwrap();
        // An unreadable path must not be touched when the flags are invalid.
        assert!(matches!(
            resolve(&mut e, -100, 0, 0x1),
            Ok(Resolution::Errno(EINVAL))
        ));
    }

    #[test]
    fn a_non_empty_path_is_resolved_against_the_modeled_vfs() {
        let mut e = Engine::new().unwrap();
        let pointer = path(&mut e, "/data/file");
        assert_eq!(
            resolve(&mut e, -100, pointer, AT_SYMLINK_NOFOLLOW).unwrap(),
            Resolution::Path(b"/data/file".to_vec())
        );
        // An unmodeled path still has no node to report.
        assert!(matches!(
            node(&e, b"/data/file"),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn first_launch_has_app_directories_but_no_saved_preferences() {
        let mut e = Engine::new().unwrap();
        for root in ["/data/data/example.app", "/data/user/0/example.app"] {
            e.mount_read_only(root.as_bytes(), []).unwrap();
            assert_eq!(
                node(&e, root.as_bytes()).unwrap(),
                Some(super::super::stat::Node::DEFAULT_DIRECTORY)
            );
            let file = format!("{root}/shared_prefs/star_est.xml");
            assert_eq!(
                crate::files::open_path(&mut e, file.as_bytes(), 2).unwrap(),
                Err(2)
            );
            assert_eq!(node(&e, file.as_bytes()).unwrap(), None);
        }
        assert!(matches!(
            node(&e, b"/data/data/other"),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn a_declared_writable_directory_and_file_report_their_kind() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/data/user/0/app/files").unwrap();
        e.seed_writable_directory("/data/user/0/app/files/mmkv")
            .unwrap();
        e.seed_writable_file("/data/user/0/app/files/state", b"abcd")
            .unwrap();
        assert_eq!(
            node(&e, b"/data/user/0/app/files/mmkv").unwrap(),
            Some(super::super::stat::Node::DEFAULT_DIRECTORY)
        );
        assert_eq!(
            node(&e, b"/data/user/0/app/files/state").unwrap(),
            Some(super::super::stat::Node::regular(4))
        );
        // A name the root does not hold does not exist.
        assert_eq!(node(&e, b"/data/user/0/app/files/absent").unwrap(), None);
        // The root itself is a directory.
        assert_eq!(
            node(&e, b"/data/user/0/app/files").unwrap(),
            Some(super::super::stat::Node::DEFAULT_DIRECTORY)
        );
    }

    #[test]
    fn the_guest_call_reports_enoent_without_touching_the_buffer() {
        let mut e = Engine::new().unwrap();
        let pointer = path(&mut e, "");
        let buffer = e.alloc_data(128, 8).unwrap();
        e.write(buffer, &[0xff; 128]).unwrap();
        e.uc.reg_write(RegisterARM64::X0, (-100_i64) as u64)
            .unwrap();
        e.uc.reg_write(RegisterARM64::X1, pointer).unwrap();
        e.uc.reg_write(RegisterARM64::X2, buffer).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 0x100).unwrap();
        super::super::dispatch(&mut e, 79, 0, super::super::Abi::Raw, 0).unwrap();
        assert_eq!(e.reg(0).unwrap(), u64::MAX - 1);
        assert_eq!(e.read(buffer, 128).unwrap(), [0xff; 128]);
    }
}
