//! Android 16 SQLiteOpenHelper.java:391–408,460–463 and
//! FileUtils.java:101–110,184–201. Neither UID nor GID changes.
use crate::{
    files::{path_kind, PathKind},
    java::{bootstrap::log, file},
    strings, Engine, Error,
};

// ErrnoException.java:59–65 and bionic_errdefs.h:40,43,58,68,74.
// FileUtils logs the failure and returns errno. SQLiteOpenHelper does not
// inspect that return value. VM linking failures remain engine errors.
fn warn(e: &mut Engine, path: &[u8], errno: u32) -> Result<(), Error> {
    let error = match errno {
        2 => "ENOENT (No such file or directory)",
        5 => "EIO (I/O error)",
        20 => "ENOTDIR (Not a directory)",
        30 => "EROFS (Read-only file system)",
        36 => "ENAMETOOLONG (File name too long)",
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unmodeled database chmod errno {errno}"
            )))
        }
    };
    let mut message = b"Failed to chmod(".to_vec();
    message.extend_from_slice(path);
    message.extend_from_slice(b"): android.system.ErrnoException: chmod failed: ");
    message.extend_from_slice(error.as_bytes());
    log::system_warning(e, b"FileUtils", &message)
}

pub(in crate::java) fn set_file_permissions_for_db(e: &mut Engine, id: u64) -> Result<(), Error> {
    let path = strings::encode_art_utf8(&strings::contents(e, file::path(e, id)?)?);
    let result = match path_kind(e, &path)? {
        Err(errno) => Err(errno),
        Ok(PathKind::Regular) if e.mounts.lookup(&path).is_some() => Err(30),
        Ok(PathKind::Regular) => {
            let root = e.writable_root(&path).ok_or_else(|| {
                Error::JavaLinkingUnavailable("database chmod outside guest storage".into())
            })?;
            root.set_file_permissions(&path, 0o660)
        }
        Ok(_) => {
            return Err(Error::JavaLinkingUnavailable(
                "database chmod on non-regular file".into(),
            ))
        }
    };
    match result {
        Ok(()) => Ok(()),
        Err(errno) => warn(e, &path, errno),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{application::context_fixture, instances};

    fn new_file(e: &mut Engine, path: &str) -> u64 {
        let id = instances::allocate(e, super::super::OWNER, "Ljava/io/File;").unwrap();
        let text = e.new_string(path).unwrap();
        file::initialize(e, id, text).unwrap();
        id
    }

    #[test]
    fn resets_only_the_database_after_open_and_preserves_file_identity() {
        let (mut e, ..) = context_fixture();
        e.mount_writable(b"/guest").unwrap();
        e.seed_writable_file("/guest/db", b"abc").unwrap();
        e.seed_writable_file("/guest/db-journal", b"old").unwrap();
        let fd = crate::files::open_path(&mut e, b"/guest/db", 2)
            .unwrap()
            .unwrap();
        let id = new_file(&mut e, "/guest//db");
        set_file_permissions_for_db(&mut e, id).unwrap();
        assert_eq!(e.descriptors.writable_metadata(fd), Some((3, 0o660)));
        let root = e.writable_root(b"/guest/db").unwrap();
        assert_eq!(root.file_metadata(b"/guest/db-journal"), Some((3, 0o600)));
        assert_eq!(root.directory_permissions(b"/guest"), Some(0o700));
        assert_eq!(root.read(b"/guest/db").unwrap(), b"abc");
        assert!(e.system_log.records().is_empty());
    }

    #[test]
    fn guest_chmod_failure_logs_to_system_without_creating_a_missing_database() {
        let (mut e, ..) = context_fixture();
        e.mount_writable(b"/guest").unwrap();
        let file = new_file(&mut e, "/guest/removed");
        set_file_permissions_for_db(&mut e, file).unwrap();
        assert_eq!(e.writable_file_bytes("/guest/removed"), None);
        assert_eq!(e.system_log.records().back().unwrap(),b"\x05FileUtils\0Failed to chmod(/guest/removed): android.system.ErrnoException: chmod failed: ENOENT (No such file or directory)\0");
        let unknown = new_file(&mut e, "/outside/db");
        assert!(set_file_permissions_for_db(&mut e, unknown).is_err());
        assert_eq!(e.system_log.records().len(), 1);
    }
}
