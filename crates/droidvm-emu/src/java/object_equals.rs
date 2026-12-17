//! Equals declarations and the completeness boundary for sparse SDK models.
use crate::{Engine, Error};
use droidvm_apk::dex::Method;
pub(super) const SIGNATURE: &str = "(Ljava/lang/Object;)Z";
fn flags(class: &str) -> Option<u32> {
    Some(match class {
        "java/lang/Object"
        | "java/lang/Integer"
        | "java/lang/Long"
        | "java/lang/Short"
        | "java/lang/Byte"
        | "java/lang/Float"
        | "java/lang/Double"
        | "java/lang/Boolean"
        | "java/lang/Character"
        | "java/util/AbstractList"
        | "java/util/AbstractSet"
        | "java/util/AbstractMap"
        | "java/util/concurrent/CopyOnWriteArrayList" => 1,
        "java/lang/Enum" => 0x11,
        _ => return None,
    })
}
pub(super) fn definition(class: &str) -> Option<Method> {
    flags(class).map(|access_flags| Method {
        name: "equals".into(),
        descriptor: SIGNATURE.into(),
        access_flags,
        code: None,
    })
}
pub(super) fn declared(e: &Engine, class: &str, name: &str, sig: &str) -> Result<bool, Error> {
    let Some(flags) = flags(class) else {
        return Ok(false);
    };
    if name != "equals" || sig != SIGNATURE {
        return Ok(false);
    }
    if class == "java/lang/Object" {
        super::bootstrap::validate_object(e)?;
        return Ok(true);
    }
    if !e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition
                .methods
                .iter()
                .filter(|m| m.name == name && m.descriptor == sig)
                .count()
                == 1
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == sig && m.access_flags == flags && m.code.is_none()
            })
    }) {
        return Err(Error::JavaLinkingUnavailable(format!(
            "untrusted {class}.equals declaration"
        )));
    }
    Ok(true)
}
pub(super) fn audit_chain(e: &Engine, descriptor: &str) -> Result<(), Error> {
    let mut class = super::classes::name(descriptor)?;
    for _ in 0..128 {
        let c = &e.java_methods.classes[&class];
        if c.source.is_none() {
            if flags(&class).is_some() {
                declared(e, &class, "equals", SIGNATURE)?;
            } else if class != "java/lang/Number"
                || c.bootstrap_shape.is_none()
                || c.definition.parent.as_deref() != Some("Ljava/lang/Object;")
                || c.definition
                    .methods
                    .iter()
                    .any(|m| m.name == "equals" && m.descriptor == SIGNATURE)
            {
                return Err(Error::JavaLinkingUnavailable(format!(
                    "Object.equals receiver {descriptor}: unaudited bootstrap ancestor {class}"
                )));
            }
        }
        let Some(parent) = &c.definition.parent else {
            return Ok(());
        };
        class = super::classes::name(parent)?;
    }
    Err(Error::JavaLinkingUnavailable(
        "excessive equals hierarchy".into(),
    ))
}
