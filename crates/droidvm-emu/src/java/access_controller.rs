//! Android 16 libcore AccessController.java:144 and AccessControlContext.java:43.
use super::{bootstrap::shapes::Initializer, classes, constructors, instances};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/security/AccessController";
const CONTEXT: &str = "java/security/AccessControlContext";
const DESCRIPTOR: &str = "()Ljava/security/AccessControlContext;";

pub(super) fn definition(class: &str) -> Option<Method> {
    (class == OWNER).then(|| Method {
        name: "getContext".into(),
        descriptor: DESCRIPTOR.into(),
        access_flags: 9,
        code: None,
    })
}

fn check(e: &Engine, name: &str) -> Result<(), Error> {
    let class = e
        .java_methods
        .classes
        .get(name)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(name.into()))?;
    let def = &class.definition;
    if class.source.is_some()
        || def.name != format!("L{name};")
        || def.parent.as_deref() != Some("Ljava/lang/Object;")
        || def.access_flags != 0x11
        || !def.fields.is_empty()
        || !def.interfaces.is_empty()
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(Initializer::Empty)
        )
    {
        return Err(Error::InvalidJavaMethod(format!(
            "unexpected bootstrap declaration for {name}"
        )));
    }
    Ok(())
}

pub(super) fn declared(
    e: &Engine,
    class: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if class != OWNER || name != "getContext" || descriptor != DESCRIPTOR {
        return Ok(false);
    }
    check(e, OWNER)?;
    if !e.java_methods.classes[OWNER]
        .definition
        .methods
        .iter()
        .any(|m| {
            m.name == name && m.descriptor == descriptor && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected AccessController.getContext declaration".into(),
        ));
    }
    Ok(true)
}

pub(super) fn get_context(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    classes::initialize_engine(e, CONTEXT, e.current_tid)?;
    check(e, CONTEXT)?;
    let object = instances::allocate(e, OWNER, "Ljava/security/AccessControlContext;")?;
    constructors::bootstrap(e, object, CONTEXT, &[])?;
    Ok(object)
}
