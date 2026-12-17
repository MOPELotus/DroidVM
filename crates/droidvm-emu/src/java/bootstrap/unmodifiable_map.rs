//! Android 16 Collections.java:1673–1695. This factory returns a view
//! over the original Map and reuses only the exact `UnmodifiableMap` class.
use crate::java::{
    assignability,
    bytecode::{Register, Returned},
    constructors::{self, throwable},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const COLLECTIONS: &str = "java/util/Collections";
pub(super) const WRAPPER: &str = "java/util/Collections$UnmodifiableMap";
const MAP: &str = "Ljava/util/Map;";
const NAME: &str = "unmodifiableMap";
const DESC: &str = "(Ljava/util/Map;)Ljava/util/Map;";

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == COLLECTIONS).then(|| Method {
        name: NAME.into(),
        descriptor: DESC.into(),
        access_flags: 9,
        code: None,
    })
}
fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Collections.unmodifiableMap declaration or argument".into())
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if owner != COLLECTIONS || descriptor != DESC || name != NAME {
        return Ok(false);
    }
    let c = e
        .java_methods
        .classes
        .get(COLLECTIONS)
        .ok_or_else(invalid)?;
    let mut methods = c
        .definition
        .methods
        .iter()
        .filter(|m| m.name == name && m.descriptor == descriptor);
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !methods
            .next()
            .is_some_and(|m| m.access_flags == 9 && m.code.is_none())
        || methods.next().is_some()
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(e: &mut Engine, args: &[Register]) -> Result<Returned, Error> {
    let backing = match args {
        [Register::Reference(id)] => *id,
        [Register::Word(0)] => 0,
        _ => return Err(invalid()),
    };
    wrap(e, backing).map(Returned::Reference)
}

pub(super) fn wrap(e: &mut Engine, backing: u64) -> Result<u64, Error> {
    if backing == 0 {
        let message="Attempt to invoke virtual method 'java.lang.Class java.lang.Object.getClass()' on a null object reference";
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, message)?,
        });
    }
    if !assignability::reference(e, backing, MAP)? {
        return Err(invalid());
    }
    let map = e
        .java_instances
        .values
        .get(&backing)
        .filter(|m| m.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    if map.class == WRAPPER {
        return Ok(backing);
    }
    constructors::class_value::construct(e, &[WRAPPER], |e, id, owner| {
        constructors::assign(e, id, owner, "m", MAP, Value::Reference(backing))
    })
}
