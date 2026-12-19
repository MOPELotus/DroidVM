//! Android 16 Throwable.java:435–437 and InvocationTargetException.java:63–110.
use super::{Engine, Error, MemberReference, Operand, INVOCATION_TARGET, THROWABLE};
use crate::java::{
    fields,
    linking::{self, Dispatch},
    monitor,
};
use droidvm_apk::dex::Method;

const DESCRIPTOR: &str = "()Ljava/lang/Throwable;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[(&str, u32)] = match owner {
        THROWABLE => &[("getCause", 0x20001)],
        INVOCATION_TARGET => &[("getCause", 1), ("getTargetException", 1)],
        _ => &[],
    };
    methods.iter().map(|&(name, access_flags)| Method {
        name: name.into(),
        descriptor: DESCRIPTOR.into(),
        access_flags,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if desc != DESCRIPTOR {
        return Ok(false);
    }
    let Some(method) = definitions(owner).find(|v| v.name == name) else {
        return Ok(false);
    };
    if e.java_methods.classes.get(owner).is_none_or(|class| {
        class.source.is_some()
            || class.bootstrap_shape.is_none()
            || !class.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == method.access_flags
                    && m.code.is_none()
            })
    }) {
        return Err(super::super::invalid("invalid Throwable cause declaration"));
    }
    Ok(true)
}

pub(super) fn target(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let field = MemberReference {
        owner: format!("L{INVOCATION_TARGET};"),
        name: "target".into(),
        descriptor: "Ljava/lang/Throwable;".into(),
    };
    let Operand::Reference(value) = fields::read_instance(e, INVOCATION_TARGET, &field, 2, id)?
    else {
        return Err(Error::InvalidJavaField(field.name));
    };
    Ok(value)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    method: &MemberReference,
    id: u64,
    dispatch: Dispatch,
) -> Result<u64, Error> {
    let (owner, _) = linking::virtual_method(e, THROWABLE, method, id, dispatch)?;
    if !declared(e, &owner, &method.name, &method.descriptor)? {
        return Err(Error::JavaLinkingUnavailable(
            "unmodeled getCause override".into(),
        ));
    }
    if owner == INVOCATION_TARGET {
        return target(e, id);
    }
    monitor::synchronized(e, id, |e| {
        let field = MemberReference {
            owner: format!("L{THROWABLE};"),
            name: "cause".into(),
            descriptor: "Ljava/lang/Throwable;".into(),
        };
        let Operand::Reference(value) = fields::read_instance(e, THROWABLE, &field, 2, id)? else {
            return Err(Error::InvalidJavaField(field.name));
        };
        Ok(if value == id { 0 } else { value })
    })
}
