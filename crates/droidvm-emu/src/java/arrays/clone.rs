//! Android 16 Object.java:244–255,271–288. Every array is Cloneable.
//! Resolve access on the symbolic type, but allocate the runtime array type.
use super::{allocate_initialized, invalid, Contents, Engine, Error, Init};
use crate::java::{assignability, constructors::throwable, types};
use droidvm_apk::dex::MemberReference;

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
) -> Result<u64, Error> {
    types::resolve(e, caller, &target.owner)?;
    if receiver == 0 {
        let method = types::pretty_method(target)?;
        let message =
            format!("Attempt to invoke virtual method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &message)?,
        });
    }
    if !assignability::reference(e, receiver, &target.owner)? {
        return Err(invalid("incompatible array clone receiver"));
    }
    let array = e
        .java_arrays
        .values
        .get(&receiver)
        .ok_or_else(|| invalid("array clone receiver"))?;
    let init = match array.contents {
        Contents::Primitive { .. } => Init::CopyPrimitive(receiver),
        Contents::References(_) => Init::CopyReferences(receiver),
    };
    let descriptor = array.descriptor.clone();
    let len = i32::try_from(array.length()).map_err(|_| invalid("array length overflow"))?;
    allocate_initialized(e, &descriptor, len, init)
}
