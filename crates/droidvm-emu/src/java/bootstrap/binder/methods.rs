//! Binder.java:753–793 and IBinder.java:212–238. Only the local Binder
//! implementation can answer without a transaction.
use super::{attach, Engine, Error, OWNER};
use crate::java::{
    assignability,
    bytecode::{Register, Returned},
    constructors::throwable,
    linking::{virtual_method, Dispatch},
    types,
    values::Value,
};
use crate::strings;
use droidvm_apk::dex::{MemberReference, Method};
pub(in crate::java) const INTERFACE: &str = "android/os/IBinder";
const IFACE: &str = "Landroid/os/IInterface;";
const STRING: &str = "Ljava/lang/String;";
const METHODS: &[(&str, &str)] = &[
    ("getInterfaceDescriptor", "()Ljava/lang/String;"),
    ("pingBinder", "()Z"),
    ("isBinderAlive", "()Z"),
    (
        "queryLocalInterface",
        "(Ljava/lang/String;)Landroid/os/IInterface;",
    ),
    (
        "attachInterface",
        "(Landroid/os/IInterface;Ljava/lang/String;)V",
    ),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .iter()
        .filter(move |&&(name, _)| {
            owner == OWNER || (owner == INTERFACE && name != "attachInterface")
        })
        .map(move |&(name, ty)| Method {
            name: name.into(),
            descriptor: ty.into(),
            access_flags: if owner == OWNER { 1 } else { 0x401 },
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    let Some(expected) = definitions(owner).find(|m| m.name == name && m.descriptor == desc) else {
        return Ok(false);
    };
    let class = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || (class.definition.access_flags & 0x200 != 0) != (owner == INTERFACE)
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags == expected.access_flags
                && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid local Binder call".into())
}
fn reference(e: &mut Engine, arg: Register, ty: &str) -> Result<u64, Error> {
    match arg {
        Register::Word(0) => Ok(0),
        Register::Reference(id) if assignability::reference(e, id, ty)? => Ok(id),
        _ => Err(invalid()),
    }
}
fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match e.java_instances.values[&id]
        .fields
        .get(&(OWNER.into(), name.into(), ty.into()))
    {
        Some(&Value::Reference(value)) => Ok(value),
        _ => Err(invalid()),
    }
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    opcode: u8,
) -> Result<Option<Returned>, Error> {
    let (class, dispatch, kind) = match target.owner.as_str() {
        "Landroid/os/IBinder;" => (INTERFACE, Dispatch::Interface, "interface"),
        "Landroid/os/Binder;" => (OWNER, Dispatch::Virtual, "virtual"),
        _ => return Ok(None),
    };
    if !declared(e, class, &target.name, &target.descriptor)? {
        return Ok(None);
    }
    if !matches!(
        (dispatch, opcode),
        (Dispatch::Virtual, 0x6e | 0x74) | (Dispatch::Interface, 0x72 | 0x78)
    ) {
        return Err(invalid());
    }
    if id == 0 {
        let method = types::pretty_method(target)?;
        let message =
            format!("Attempt to invoke {kind} method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &message)?,
        });
    }
    let (owner, index) = virtual_method(e, caller, target, id, dispatch)?;
    if owner != OWNER {
        return Ok(None);
    }
    resolved(e, target, index, id, args).map(Some)
}

// Called only after virtual, interface or nonvirtual resolution selected Binder.
pub(in crate::java) fn resolved(
    e: &mut Engine,
    target: &MemberReference,
    index: usize,
    id: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    let implementation = &e.java_methods.classes[OWNER];
    let method = &implementation.definition.methods[index];
    if implementation.source.is_some()
        || implementation.bootstrap_shape.is_none()
        || method.name != target.name
        || method.descriptor != target.descriptor
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    e.check_local_binder(id)?;
    let descriptor = field(e, id, "mDescriptor", STRING)?;
    Ok(match (target.name.as_str(), args) {
        ("getInterfaceDescriptor", []) => Returned::Reference(descriptor),
        ("pingBinder" | "isBinderAlive", []) => Returned::Word(1),
        ("queryLocalInterface", [name]) => {
            let name = reference(e, *name, STRING)?;
            let owner = if descriptor != 0
                && name != 0
                && strings::contents(e, descriptor)? == strings::contents(e, name)?
            {
                field(e, id, "mOwner", IFACE)?
            } else {
                0
            };
            Returned::Reference(owner)
        }
        ("attachInterface", [owner, name]) => {
            let owner = reference(e, *owner, IFACE)?;
            let name = reference(e, *name, STRING)?;
            attach(e, id, owner, name)?;
            Returned::Void
        }
        _ => return Err(invalid()),
    })
}

#[cfg(test)]
mod tests;
