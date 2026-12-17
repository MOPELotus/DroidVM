//! Android 16 libcore Enum.java:100–102,126–128. Both accessors are final.
use crate::java::{
    assignability,
    bytecode::{Register, Returned},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/lang/Enum";
const ACCESSORS: [(&str, &str); 2] = [("name", "()Ljava/lang/String;"), ("ordinal", "()I")];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    ACCESSORS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0x11,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Enum accessor or receiver".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !ACCESSORS.contains(&(name, desc)) {
        return Ok(false);
    }
    let class = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    let mut methods = class
        .definition
        .methods
        .iter()
        .filter(|m| m.name == name && m.descriptor == desc);
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !methods
            .next()
            .is_some_and(|m| m.access_flags == 0x11 && m.code.is_none())
        || methods.next().is_some()
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if !assignability::reference(e, id, "Ljava/lang/Enum;")? {
        return Err(invalid());
    }
    let obj = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    if !args.is_empty()
        || !obj.constructed_owners.contains(OWNER)
        || !(obj.construction == Construction::Complete
            || obj.construction == Construction::Running(e.current_tid))
    {
        return Err(invalid());
    }
    let descriptor = if name == "name" {
        "Ljava/lang/String;"
    } else {
        "I"
    };
    match (
        name,
        obj.fields
            .get(&(OWNER.into(), name.into(), descriptor.into())),
    ) {
        ("name", Some(Value::Reference(label)))
            if *label == 0 || crate::strings::is_string(e, *label) =>
        {
            Ok(Returned::Reference(*label))
        }
        ("ordinal", Some(Value::Int(index))) => Ok(Returned::Word(*index as u32)),
        _ => Err(invalid()),
    }
}
