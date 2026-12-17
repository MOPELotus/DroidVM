//! IoBridge.open/read and android.system.ErrnoException.getMessage.
//! Names and English descriptions follow Android 16 `bionic_errdefs.h`.
use super::{assign, Value};
use crate::java::constructors::throwable::{construct_native, Message};
use crate::{strings, Engine, Error};

pub(super) fn exception(e: &mut Engine, class: &str, message: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: construct_native(e, class, Message::Text(message))?,
    })
}

pub(super) fn errno(e: &mut Engine, path: Option<u64>, errno: u32) -> Result<Error, Error> {
    let description = match errno {
        2 => "ENOENT (No such file or directory)",
        5 => "EIO (I/O error)",
        9 => "EBADF (Bad file descriptor)",
        13 => "EACCES (Permission denied)",
        20 => "ENOTDIR (Not a directory)",
        21 => "EISDIR (Is a directory)",
        24 => "EMFILE (Too many open files)",
        36 => "ENAMETOOLONG (File name too long)",
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unmodeled guest I/O errno {errno}"
            )))
        }
    };
    let function = if path.is_some() { "open" } else { "read" };
    let owner = "android/system/ErrnoException";
    let cause = construct_native(e, owner, Message::Reference(0))?;
    let name = e.new_string(function)?;
    assign(
        e,
        cause,
        owner,
        "functionName",
        "Ljava/lang/String;",
        Value::Reference(name),
    )?;
    assign(e, cause, owner, "errno", "I", Value::Int(errno as i32))?;
    let mut units = vec![];
    let class = if let Some(id) = path {
        units.extend_from_slice(&strings::contents(e, id)?);
        units.extend(": ".encode_utf16());
        "java/io/FileNotFoundException"
    } else {
        "java/io/IOException"
    };
    units.extend(format!("{function} failed: {description}").encode_utf16());
    let message = strings::create(e, &units)?;
    let object = construct_native(e, class, Message::Reference(message))?;
    assign(
        e,
        object,
        "java/lang/Throwable",
        "cause",
        "Ljava/lang/Throwable;",
        Value::Reference(cause),
    )?;
    Ok(Error::UncaughtJavaException { object })
}
