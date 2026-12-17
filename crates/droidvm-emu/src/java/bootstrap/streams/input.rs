//! Android 16 FileInputStream.java:133–201,343–355,548–581.
//! An owning stream has its own guest descriptor. A stream constructed
//! from an existing `FileDescriptor` borrows the descriptor until close.
mod errors;
mod open;
mod read;
#[cfg(test)]
mod tests;
use super::{assign, Value, FD, GUARD, OBJ};
use crate::java::{
    bytecode::{Register, Returned},
    file_descriptor as fd,
    instances::Construction,
    linking::{self, Dispatch},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
pub(in crate::java) use open::initialize;
pub(in crate::java) use read::read;

const INPUT: &str = "java/io/InputStream";
const FILE: &str = "java/io/FileInputStream";
const GUARD_TYPE: &str = "Ldalvik/system/CloseGuard;";

fn invalid(text: &str) -> Error {
    Error::InvalidJavaObject(text.into())
}

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| invalid("missing stream field or incomplete receiver"))
}
fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, FILE, name, ty)? {
        Value::Reference(value) => Ok(value),
        _ => Err(invalid("invalid stream reference")),
    }
}

fn number(e: &mut Engine, id: u64, descriptor: u64) -> Result<i32, Error> {
    let raw = fd::number(e, descriptor)? as i32;
    if raw != -1 && field(e, id, FILE, "isFdOwner", "Z")? == Value::Boolean(true) {
        let tag = owner_tag(e, id)?;
        if fd::owner(e, descriptor)? != tag || !e.descriptors.exchange_owner_tag(raw, tag, tag) {
            return Err(invalid("guest descriptor ownership changed"));
        }
    }
    Ok(raw)
}

// IoUtils.java:97–132. Fdsan identifies FileInputStream with tag type 5.
fn owner_tag(e: &mut Engine, id: u64) -> Result<u64, Error> {
    Ok((5_u64 << 56) | u64::from(e.managed_identity_hash(id)?))
}

pub(in crate::java) fn close(e: &mut Engine, id: u64) -> Result<(), Error> {
    if field(e, id, FILE, "closed", "Z")? == Value::Boolean(true) {
        return Ok(());
    }
    let lock = reference(e, id, "closeLock", OBJ)?;
    monitor::check_synchronized(e, lock)?;
    if reference(e, id, "channel", "Ljava/nio/channels/FileChannel;")? != 0 {
        return Err(Error::JavaLinkingUnavailable("FileChannel.close".into()));
    }
    let guard = reference(e, id, "guard", GUARD_TYPE)?;
    let descriptor = reference(e, id, "fd", FD)?;
    let owns = field(e, id, FILE, "isFdOwner", "Z")? == Value::Boolean(true);
    if owns {
        number(e, id, descriptor)?;
    }
    assign(e, id, FILE, "closed", "Z", Value::Boolean(true))?;
    assign(
        e,
        guard,
        GUARD,
        "closerNameOrAllocationInfo",
        OBJ,
        Value::Reference(0),
    )?;
    if owns {
        let released = fd::release(e, descriptor)?;
        let raw = fd::number(e, released)? as i32;
        if raw != -1 && !e.descriptors.close(raw) {
            return Err(invalid("guest descriptor close failed"));
        }
    }
    Ok(())
}

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [("close", "()V"), ("read", "([BII)I")]
        .into_iter()
        .filter(move |_| matches!(class, INPUT | FILE))
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(
        target.owner.as_str(),
        "Ljava/io/InputStream;" | "Ljava/io/FileInputStream;"
    ) || e
        .java_instances
        .values
        .get(&receiver)
        .is_none_or(|v| v.class != FILE)
        || !definitions(FILE).any(|m| m.name == target.name && m.descriptor == target.descriptor)
    {
        return Ok(None);
    }
    let (owner, slot) = linking::virtual_method(e, caller, target, receiver, Dispatch::Virtual)?;
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[slot];
    if owner != FILE
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(Error::InvalidJavaMethod(
            "untrusted file input method".into(),
        ));
    }
    let value = match (target.name.as_str(), args) {
        ("close", []) => {
            close(e, receiver)?;
            Returned::Void
        }
        ("read", [array, Register::Word(offset), Register::Word(count)]) => {
            let bytes = match array {
                Register::Reference(id) => *id,
                Register::Word(0) => 0,
                _ => return Err(invalid("invalid byte array argument")),
            };
            Returned::Word(read(e, receiver, bytes, *offset as i32, *count as i32)? as u32)
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid file input arguments".into(),
            ))
        }
    };
    Ok(Some(value))
}
