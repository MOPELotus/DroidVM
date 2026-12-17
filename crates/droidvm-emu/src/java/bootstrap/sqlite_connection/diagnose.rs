//! Android 16 SQLiteConnection.java:243–277, libcore UnixPath.java:76–151,
//! 293–308, Files.java:2190,2382,2489 and UnixFileSystemProvider.java:274–310.
//! Only the diagnostic probes use the normalized path. The outer message
//! retains the original UTF-16 and the native exception as its cause.
use super::{number, text, Engine, Error, Value, CONFIG, OWNER};
use crate::{
    files::{access_path, path_kind, PathKind},
    java::constructors::throwable,
    strings,
};

fn diagnostic(e: &Engine, units: &[u16], flags: i32) -> Result<String, Error> {
    // InvalidPathException is caught by the diagnostic try block.
    let Ok(path) = String::from_utf16(units) else {
        return Ok(String::new());
    };
    if path.contains('\0') {
        return Ok(String::new());
    }
    let mut normal = String::with_capacity(path.len());
    for c in path.chars() {
        if c != '/' || !normal.ends_with('/') {
            normal.push(c);
        }
    }
    if normal.len() > 1 && normal.ends_with('/') {
        normal.pop();
    }
    let Some((prefix, _)) = normal.rsplit_once('/').filter(|(_, leaf)| !leaf.is_empty()) else {
        return Ok(": Directory not specified in the file path".into());
    };
    if !normal.starts_with('/')
        || normal
            .split('/')
            .any(|component| matches!(component, "." | ".."))
    {
        return Err(Error::JavaLinkingUnavailable(
            "SQLite path diagnostics require a modeled absolute guest path".into(),
        ));
    }
    let parent = if prefix.is_empty() { "/" } else { prefix };
    if path_kind(e, parent.as_bytes())? != Ok(PathKind::Directory) {
        return Ok(format!(": Directory {parent} doesn't exist"));
    }
    let bytes = normal.as_bytes();
    if access_path(e, bytes, 0)?.is_err() {
        let mut msg = format!(": File {normal} doesn't exist");
        if flags & 0x1000_0000 != 0 {
            msg.push_str(" and CREATE_IF_NECESSARY is set, check directory permissions");
        }
        return Ok(msg);
    }
    if access_path(e, bytes, 4)?.is_err() {
        return Ok(format!(": File {normal} is not readable"));
    }
    if path_kind(e, bytes)? == Ok(PathKind::Directory) {
        return Ok(format!(": Path {normal} is a directory"));
    }
    Ok(String::new())
}

pub(super) fn wrap(e: &mut Engine, connection: u64, cause: u64) -> Result<u64, Error> {
    let Value::Reference(config) = e.java_instances.values[&connection].fields
        [&(OWNER.into(), "mConfiguration".into(), CONFIG.into())]
    else {
        return Err(Error::InvalidJavaField("mConfiguration".into()));
    };
    let path = strings::contents(e, text(e, config, "path")?)?;
    let flags = number(e, config, "openFlags")?;
    let mut units: Vec<_> = "Cannot open database [".encode_utf16().collect();
    let message = throwable::message(e, cause)?;
    if message == 0 {
        units.extend("null".encode_utf16());
    } else {
        units.extend_from_slice(&strings::contents(e, message)?);
    }
    units.extend("] '".encode_utf16());
    units.extend_from_slice(&path);
    units.extend(format!("' with flags 0x{flags:x}").encode_utf16());
    units.extend(diagnostic(e, &path, flags)?.encode_utf16());
    let message = e.new_utf16_string(&units)?;
    throwable::sqlite_cant_open(e, message, cause)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn probe(e: &Engine, path: &str) -> Result<String, Error> {
        diagnostic(e, &path.encode_utf16().collect::<Vec<_>>(), 0x1000_0000)
    }
    #[test]
    fn directory_and_file_diagnostics_are_limited_to_the_guest_mount() {
        let mut e = Engine::new().unwrap();
        e.mount_writable(b"/db").unwrap();
        e.seed_writable_directory("/db/folder").unwrap();
        e.seed_writable_file("/db/file", b"x").unwrap();
        assert_eq!(
            probe(&e, ":memory:").unwrap(),
            ": Directory not specified in the file path"
        );
        assert_eq!(
            probe(&e, "/db/missing/leaf").unwrap(),
            ": Directory /db/missing doesn't exist"
        );
        assert_eq!(
            probe(&e, "/db//folder/").unwrap(),
            ": Path /db/folder is a directory"
        );
        assert_eq!(probe(&e, "/db/file").unwrap(), "");
        assert_eq!(probe(&e,"/db/other").unwrap(),": File /db/other doesn't exist and CREATE_IF_NECESSARY is set, check directory permissions");
        assert_eq!(probe(&e, "/db/a\0b").unwrap(), "");
        assert!(probe(&e, "/unknown/db").is_err());
    }
}
