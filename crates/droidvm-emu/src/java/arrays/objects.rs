//! Android 16 ART `jni_internal.cc`, object array slots 172–174.
use super::{allocate_initialized, can_store, try_put_reference, Init};
use crate::java::{assignability, class_queries, constructors::throwable, types::pretty_reference};
use crate::{Engine, Error};

fn create(e: &mut Engine) -> Result<u64, Error> {
    let length = e.arg(0)? as i32;
    if length < 0 {
        return Err(Error::GuestAbort("negative NewObjectArray length".into()));
    }
    let component = class_queries::descriptor(e, e.arg(1)?)?;
    if !component.starts_with(['L', '[']) {
        return Err(Error::GuestAbort(
            "primitive NewObjectArray component".into(),
        ));
    }
    let initial = e.arg(2)?;
    // ART also checks a non-null initializer for a zero-length array. Check
    // once before allocation, then repeat the same identity in every slot.
    if initial != 0 && !can_store(e, initial, &component)? {
        return Err(Error::GuestAbort(
            "incompatible NewObjectArray initializer".into(),
        ));
    }
    allocate_initialized(
        e,
        &format!("[{component}"),
        length,
        Init::JniReference(initial),
    )
}

pub(crate) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "JNI object array access with pending exception".into(),
        ));
    }
    match slot {
        172 => {
            let array = create(e)?;
            e.set_ret(array)
        }
        173 | 174 => {
            let object = e.arg(0)?;
            let index = e.arg(1)? as i32;
            let array = e
                .java_arrays
                .values
                .get(&object)
                .ok_or_else(|| super::invalid("not a live array"))?;
            let super::Contents::References(values) = &array.contents else {
                return Err(super::invalid(
                    "JNI object access requires a reference array",
                ));
            };
            // ART ObjectArray::Set checks the index before assignability.
            if index < 0 || index as usize >= values.len() {
                crate::java::BoundsException::Array
                    .raise(e, &format!("length={}; index={index}", values.len()))?;
                if slot == 173 {
                    e.set_ret(0)?;
                }
                return Ok(());
            }
            if slot == 173 {
                e.set_ret(values[index as usize])
            } else {
                let value = e.arg(2)?;
                if try_put_reference(e, object, index, value)? {
                    return Ok(());
                }
                let element = pretty_reference(&assignability::reference_descriptor(e, value)?)?;
                let target = pretty_reference(&e.java_arrays.values[&object].descriptor)?;
                throwable::raise_array_store(
                    e,
                    &format!("{element} cannot be stored in an array of type {target}"),
                )
            }
        }
        _ => Err(Error::UnsupportedJni(slot)),
    }
}
