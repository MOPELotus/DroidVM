//! Android 16 IoBridge.java:558–577 and FileInputStream.java:191–195.
use super::{assign, close_guard, errors, fd, invalid, owner_tag, Value, FD, FILE};
use crate::java::{bootstrap::new_default, constructors::throwable, file, instances};
use crate::{files, strings, Engine, Error};

fn open(e: &mut Engine, path: u64) -> Result<i32, Error> {
    let units = strings::contents(e, path)?;
    let bytes = strings::encode_art_utf8(&units);
    let result = if e.writable_root(&bytes).is_some() {
        files::open_path(e, &bytes, 0)?
    } else {
        match files::path_kind(e, &bytes)? {
            Ok(files::PathKind::Directory) => Err(21),
            Ok(_) => files::open_path(e, &bytes, 0)?,
            Err(errno) => Err(errno),
        }
    };
    match result {
        Ok(raw) => Ok(raw),
        Err(code) => Err(errors::errno(e, Some(path), code)?),
    }
}

fn publish(e: &mut Engine, id: u64, guard: u64, path: u64, raw: i32) -> Result<(), Error> {
    let descriptor = new_default(e, FILE, FD)?;
    fd::set_number(e, descriptor, raw as u32)?;
    assign(e, id, FILE, "fd", FD, Value::Reference(descriptor))?;
    assign(e, id, FILE, "isFdOwner", "Z", Value::Boolean(true))?;
    assign(
        e,
        id,
        FILE,
        "path",
        "Ljava/lang/String;",
        Value::Reference(path),
    )?;
    let tag = owner_tag(e, id)?;
    fd::set_owner(e, descriptor, tag)?;
    if !e.descriptors.exchange_owner_tag(raw, 0, tag) {
        return Err(invalid("guest descriptor already owned"));
    }
    let result = strings::intern_units(e, &"close".encode_utf16().collect::<Vec<_>>())
        .and_then(|closer| close_guard::open(e, guard, closer));
    if let Err(err) = result {
        fd::set_number(e, descriptor, u32::MAX)?;
        fd::set_owner(e, descriptor, 0)?;
        return Err(err);
    }
    Ok(())
}

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    descriptor: &str,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Reference(input)) = arg else {
        return Err(invalid("expected file path or File"));
    };
    let file_id = if input == 0 {
        0
    } else if descriptor == "(Ljava/io/File;)V" {
        if !e.java_instances.values.get(&input).is_some_and(|v| {
            v.class == "java/io/File" && v.construction == instances::Construction::Complete
        }) {
            return Err(invalid("expected a constructed java.io.File"));
        }
        input
    } else {
        let object = instances::allocate(e, FILE, "Ljava/io/File;")?;
        file::initialize(e, object, input)?;
        object
    };
    let guard = super::super::components(e, id, FILE)?;
    if file_id == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let path = file::path(e, file_id)?;
    let units = strings::contents(e, path)?;
    if file::access::is_invalid(e, file_id, &units)? {
        return Err(errors::exception(
            e,
            "java/io/FileNotFoundException",
            "Invalid file path",
        )?);
    }
    let raw = open(e, path)?;
    if let Err(error) = publish(e, id, guard, path, raw) {
        e.descriptors.close(raw);
        return Err(error);
    }
    Ok(())
}
