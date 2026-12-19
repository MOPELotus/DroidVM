//! Android 16 Binder.java:331–393,447–460 and `android_util_Binder.cpp:1155–1180`,
//! 1265–1276. Local calls only. No incoming transaction or security context.
use super::{Engine, Error, Value, OWNER};
use crate::java::{
    bytecode::{Register, Returned},
    constructors::throwable,
};
use droidvm_apk::dex::Method;

const METHODS: &[(&str, &str, u32)] = &[
    ("getCallingPid", "()I", 0x119),
    ("getCallingUid", "()I", 0x119),
    ("getCallingUidOrThrow", "()I", 0x19),
    ("clearCallingIdentity", "()J", 0x119),
    ("restoreCallingIdentity", "(J)V", 0x119),
];

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { METHODS } else { &[] })
        .iter()
        .map(|&(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}

// IPCThreadState.cpp:458–498,531–541,614–626. Keep the guest TLS value
// packed. A restored token round-trips all bits, including the PID sign.
const EXPLICIT: u64 = 1 << 30;
fn local(e: &Engine) -> Result<u64, Error> {
    let uid = e
        .application_uid
        .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
    Ok((u64::from(uid) << 32) | (u64::from(e.process_id) & !EXPLICIT))
}

pub(super) fn clear(e: &mut Engine) -> Result<u64, Error> {
    let initial = local(e)?;
    Ok(crate::pthread::binder_identity(e)?
        .replace(initial | EXPLICIT)
        .unwrap_or(initial))
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid static Binder call".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER {
        return Ok(false);
    }
    let Some(&(_, _, flags)) = METHODS.iter().find(|&&(n, d, _)| n == name && d == desc) else {
        return Ok(false);
    };
    let class = e.java_methods.classes.get(OWNER).ok_or_else(invalid)?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    method: &Method,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    let Some(&(_, _, flags)) = METHODS
        .iter()
        .find(|&&(n, d, _)| n == method.name && d == method.descriptor)
    else {
        return Ok(None);
    };
    let class = e.java_methods.classes.get(OWNER).ok_or_else(invalid)?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != flags
        || method.code.is_some()
    {
        return Err(invalid());
    }
    let initial = local(e)?;
    let result = match (method.name.as_str(), args) {
        ("clearCallingIdentity", []) => Returned::Wide(super::clear_calling_identity(e)?),
        ("restoreCallingIdentity", [Register::Word(lo), Register::Word(hi)]) => {
            *crate::pthread::binder_identity(e)? = Some((u64::from(*hi) << 32) | u64::from(*lo));
            Returned::Void
        }
        ("getCallingPid", []) => {
            let token = crate::pthread::binder_identity(e)?.unwrap_or(initial);
            let sign = (token & (1 << 31)) >> 1;
            Returned::Word(((token & !EXPLICIT) | sign) as u32)
        }
        (name @ ("getCallingUid" | "getCallingUidOrThrow"), []) => {
            let token = crate::pthread::binder_identity(e)?.unwrap_or(initial);
            if name == "getCallingUidOrThrow" && token & EXPLICIT == 0 {
                let Some(Value::Boolean(handling)) = e.java_methods.classes[OWNER]
                    .fields
                    .get(&("sIsHandlingBinderTransaction".into(), "Z".into()))
                else {
                    return Err(invalid());
                };
                if !handling {
                    return Err(Error::UncaughtJavaException {
                        object: throwable::construct_native(
                            e,
                            "java/lang/IllegalStateException",
                            throwable::Message::Text(concat!(
                                "Thread is not in a binder transaction, and the calling identity ",
                                "has not been explicitly set with clearCallingIdentity"
                            )),
                        )?,
                    });
                }
            }
            Returned::Word((token >> 32) as u32)
        }
        _ => return Err(invalid()),
    };
    Ok(Some(result))
}
