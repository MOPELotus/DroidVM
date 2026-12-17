//! Android 16 Arrays.java:4523–4525,4540–4582. Fixed-size list views.
//! The original reference array is live. Only toArray creates a snapshot.
use super::{array, declared, ARRAY, AS_LIST};
use crate::java::{
    arrays, assignability,
    bytecode::{Register, Returned},
    classes,
    constructors::{assign, class_value::construct, throwable},
    instances::Construction,
    linking::{virtual_method, Dispatch},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(super) const ARRAYS: &str = "java/util/Arrays";
pub(super) const DESC: &str = "([Ljava/lang/Object;)Ljava/util/List;";

pub(in crate::java::bytecode) fn invoke(
    e: &mut Engine,
    class: &str,
    method: &Method,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if class != ARRAYS || method.name != "asList" || method.descriptor != DESC {
        return Ok(None);
    }
    if method.access_flags != 0x89 || method.code.is_some() || !declared(e, ARRAYS, "asList", DESC)?
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Arrays.asList declaration".into(),
        ));
    }
    let source = match args {
        [Register::Word(0)] => 0,
        [Register::Reference(id)] => *id,
        _ => return Err(Error::InvalidJavaMethod("expected one array".into())),
    };
    classes::initialize_engine(e, AS_LIST, e.current_tid)?;
    classes::initialize_engine(e, "java/util/Objects", e.current_tid)?;
    if source == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    if !assignability::reference(e, source, ARRAY)? {
        return Err(Error::InvalidJavaArray("asList requires Object[]".into()));
    }
    let id = construct(
        e,
        &[
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            AS_LIST,
        ],
        |e, id, owner| {
            if owner == AS_LIST {
                assign(e, id, owner, "a", ARRAY, Value::Reference(source))?;
            }
            Ok(())
        },
    )?;
    Ok(Some(Returned::Reference(id)))
}

// Compatibility change 202956589 defaults to enabled from target SDK 35.
// No override table is installed for the single-APK environment.
fn snapshot(e: &mut Engine, source: u64, len: i32) -> Result<u64, Error> {
    let preserve = if arrays::descriptor(e, source) == Some(ARRAY) {
        true
    } else {
        e.java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing Arrays.asList target SDK".into()))?
            .application_version()?
            .target_sdk
            < 35
    };
    arrays::copy_of::snapshot(e, source, len, preserve)
}

pub(in crate::java::bytecode) fn query(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    interface: bool,
) -> Result<Option<Returned>, Error> {
    if !matches!(
        (target.name.as_str(), target.descriptor.as_str()),
        ("size", "()I") | ("toArray", "()[Ljava/lang/Object;")
    ) || !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == AS_LIST && v.construction == Construction::Complete)
    {
        return Ok(None);
    }
    let mode = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (owner, _) = virtual_method(e, caller, target, id, mode)?;
    if owner != AS_LIST || !declared(e, AS_LIST, &target.name, &target.descriptor)? {
        return Err(Error::InvalidJavaMethod(
            "unexpected array view dispatch".into(),
        ));
    }
    let source = array(e, id, AS_LIST, "a")?;
    let len = i32::try_from(arrays::length(e, source)?)
        .map_err(|_| Error::InvalidJavaArray("oversized backing array".into()))?;
    Ok(Some(if target.name == "size" {
        Returned::Word(len as u32)
    } else {
        Returned::Reference(snapshot(e, source, len)?)
    }))
}
