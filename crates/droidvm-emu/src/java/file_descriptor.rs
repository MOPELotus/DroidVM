//! Android 16 FileDescriptor.java. Java descriptor identity is independent
//! of the lifetime of the underlying open file description.
use super::{
    bootstrap,
    fields::{self, Operand},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
const FD: &str = "java/io/FileDescriptor";
const DESC: &str = "Ljava/io/FileDescriptor;";
const METHODS: [(&str, &str, u32); 6] = [
    ("valid", "()Z", 1),
    ("getInt$", "()I", 17),
    ("setInt$", "(I)V", 17),
    ("getOwnerId$", "()J", 1),
    ("setOwnerId$", "(J)V", 1),
    ("release$", "()Ljava/io/FileDescriptor;", 1),
];
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == FD)
        .map(|(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}
pub(super) fn declared(e: &Engine, owner: &str, name: &str, sig: &str) -> Result<bool, Error> {
    if owner != FD {
        return Ok(false);
    }
    let Some((_, _, flags)) = METHODS.iter().find(|(n, d, _)| *n == name && *d == sig) else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(FD).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == sig
                    && m.access_flags == *flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "untrusted FileDescriptor method".into(),
        ));
    }
    Ok(true)
}
fn field(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: DESC.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}
pub(super) fn append(e: &Engine, fd: i32) -> bool {
    e.descriptors.status_flags(fd).unwrap_or(u32::MAX) & 0x400 != 0
}
pub(super) fn number(e: &mut Engine, id: u64) -> Result<u32, Error> {
    let Operand::Word(n) = fields::read_instance(e, FD, &field("descriptor", "I"), 0, id)? else {
        return Err(Error::InvalidJavaField("invalid descriptor".into()));
    };
    Ok(n)
}
pub(super) fn owner(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let Operand::Wide(n) = fields::read_instance(e, FD, &field("ownerId", "J"), 1, id)? else {
        return Err(Error::InvalidJavaField("invalid descriptor owner".into()));
    };
    Ok(n)
}
fn assign(e: &mut Engine, id: u64, n: u32) -> Result<(), Error> {
    fields::write_instance(
        e,
        FD,
        "setInt$",
        &field("descriptor", "I"),
        0,
        id,
        Operand::Word(n),
    )
}
pub(super) fn set_number(e: &mut Engine, id: u64, n: u32) -> Result<(), Error> {
    assign(e, id, n)?;
    if n != u32::MAX {
        let flag = append(e, n as i32);
        fields::write_instance(
            e,
            FD,
            "setInt$",
            &field("append", "Z"),
            3,
            id,
            Operand::Word(flag.into()),
        )?;
    }
    Ok(())
}
pub(super) fn set_owner(e: &mut Engine, id: u64, value: u64) -> Result<(), Error> {
    fields::write_instance(
        e,
        FD,
        "setOwnerId$",
        &field("ownerId", "J"),
        1,
        id,
        Operand::Wide(value),
    )
}
pub(super) fn release(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let result = bootstrap::new_default(e, FD, DESC)?;
    let Operand::Reference(lock) =
        fields::read_instance(e, FD, &field("releaseLock", "Ljava/lang/Object;"), 2, id)?
    else {
        return Err(Error::InvalidJavaField("invalid release lock".into()));
    };
    monitor::check_synchronized(e, lock)?;
    let fd = number(e, id)?;
    let tag = owner(e, id)?;
    // release$ assigns the raw fields, leaving the new object's append flag false.
    assign(e, result, fd)?;
    set_owner(e, result, tag)?;
    assign(e, id, u32::MAX)?;
    set_owner(e, id, 0)?;
    Ok(result)
}
