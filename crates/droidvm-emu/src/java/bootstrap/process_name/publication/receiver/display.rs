//! Android 16 LoadedApk.java:1889–1894, Handler.java:956–960 and
//! Object.java:315–317. Receiver keys already passed `check_identity_key`.
use super::{invalid, throwable, Engine, Error};
use crate::java::{bytecode, class_queries, classes, instances};
use crate::strings;

// A DEX child can override toString on the way to either framework class.
// Never format such an object as its parent when the override can't run.
fn append(e: &mut Engine, units: &mut Vec<u16>, id: u64, base: &str) -> Result<(), Error> {
    let mut owner = e
        .java_instances
        .values
        .get(&id)
        .ok_or_else(invalid)?
        .class
        .clone();
    for _ in 0..e.java_methods.classes.len() {
        if owner == base {
            let mirror = instances::object_class(e, id)?;
            let name = class_queries::binary_name(e, mirror)?;
            let hash = e.managed_identity_hash(id)?;
            let handler = base == "android/os/Handler";
            if handler {
                units.extend("Handler (".encode_utf16());
            }
            units.extend_from_slice(&strings::contents(e, name)?);
            let suffix = if handler {
                format!(") {{{hash:x}}}")
            } else {
                format!("@{hash:x}")
            };
            units.extend(suffix.encode_utf16());
            return Ok(());
        }
        let class = e.java_methods.classes.get(&owner).ok_or_else(invalid)?;
        if class
            .definition
            .methods
            .iter()
            .any(|m| m.name == "toString" && m.descriptor == "()Ljava/lang/String;")
        {
            let text = bytecode::object_text(e, id)?;
            if text == 0 {
                units.extend("null".encode_utf16());
            } else {
                units.extend_from_slice(&strings::contents(e, text)?);
            }
            return Ok(());
        }
        if class.source.is_none() && owner != "android/app/ActivityThread$H" {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unverified toString for {owner}"
            )));
        }
        owner = classes::name(class.definition.parent.as_deref().ok_or_else(invalid)?)?;
    }
    Err(invalid())
}

pub(super) fn mismatch(
    e: &mut Engine,
    receiver: u64,
    previous: u64,
    next: u64,
) -> Result<u64, Error> {
    let mut units: Vec<_> = "Receiver ".encode_utf16().collect();
    append(e, &mut units, receiver, "android/content/BroadcastReceiver")?;
    units.extend(" registered with differing handler (was ".encode_utf16());
    append(e, &mut units, previous, "android/os/Handler")?;
    units.extend(" now ".encode_utf16());
    append(e, &mut units, next, "android/os/Handler")?;
    units.push(u16::from(b')'));
    let message = e.new_utf16_string(&units)?;
    let object = throwable::construct_native(
        e,
        throwable::ILLEGAL_STATE,
        throwable::Message::Reference(message),
    )?;
    Err(Error::UncaughtJavaException { object })
}
