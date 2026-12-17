//! Android 16 File.java:612–616,651–653, UnixFileSystem.java:190–192,241–248,
//! `UnixFileSystem_md.c:108–128` and `canonicalize_md.c:169–239,249–358`.
//! Under a declared guest directory, neither mount backend supports symlinks.
//! A missing suffix is collapsed after resolving the existing prefix, giving
//! the same spelling as a present file. No host path lookup is performed.
use super::{access, constructors::throwable, Engine, Error, Value, FILE, FILE_SYSTEM};
use crate::{java::instances, strings};

fn unsupported() -> Error {
    Error::JavaLinkingUnavailable("canonicalization outside a modeled guest directory".into())
}

fn directory<'a>(e: &'a Engine, path: &[u8]) -> Result<&'a [u8], Error> {
    if let Some(dir) = e.writable.iter().find(|r| r.contains(path)) {
        return Ok(dir.root());
    }
    e.mounts
        .roots()
        .find(|root| {
            path.strip_prefix(*root)
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(b"/"))
                && matches!(
                    e.mounts.lookup(root),
                    Some(Ok(droidvm_fs::Mounted::Directory))
                )
        })
        .ok_or_else(unsupported)
}

pub(in crate::java) fn path(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let raw = strings::contents(e, super::path(e, id)?)?;
    if access::is_invalid(e, id, &raw)? {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/io/IOException",
                throwable::Message::Text("Invalid file path"),
            )?,
        });
    }
    if !matches!(
        e.java_methods.classes[FILE_SYSTEM]
            .fields
            .get(&("useCanonCaches".into(), "Z".into())),
        Some(Value::Boolean(false))
    ) {
        return Err(Error::JavaLinkingUnavailable(
            "File canonical path cache".into(),
        ));
    }
    let abs = super::absolute(e, id)?;
    let full = String::from_utf16(&strings::contents(e, abs)?).map_err(|_| unsupported())?;
    if full.len() >= 4096 || full.split('/').any(|part| part.len() > 255) {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/io/IOException",
                throwable::Message::Text("File name too long"),
            )?,
        });
    }
    // The process root has no components to resolve. This does not
    // authorize lookups beneath it or traversal out of a declared mount.
    if full == "/" {
        return e.new_string("/");
    }
    let root = directory(e, full.as_bytes()).map_err(|_| {
        Error::JavaLinkingUnavailable(format!(
            "canonicalization outside a modeled guest directory: {full}"
        ))
    })?;
    let mut result = full[..root.len()].to_owned();
    for part in full[root.len()..].split('/') {
        match part {
            "" | "." => (),
            ".." => {
                // Traversing above the mounted root could encounter unmodeled
                // links or the API-dependent parent-of-root compatibility case.
                if result.len() == root.len() {
                    return Err(unsupported());
                }
                result.truncate(result.rfind('/').ok_or_else(unsupported)?);
            }
            _ => {
                result.push('/');
                result.push_str(part);
            }
        }
    }
    e.new_string(&result)
}

pub(in crate::java) fn file(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let path = path(e, id)?;
    let result = instances::allocate(e, FILE, "Ljava/io/File;")?;
    super::initialize(e, result, path)?;
    Ok(result)
}
