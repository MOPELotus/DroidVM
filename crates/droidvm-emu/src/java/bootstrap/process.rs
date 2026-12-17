//! Android 16 Process.java. Only SDK constants require initialization in this subset.
use crate::{
    java::bytecode::{Register, Returned},
    Engine, Error,
};
use droidvm_apk::dex::Method;
const OWNER: &str = "android/os/Process";
// Exact static sdk signatures from hiddenapi-flags.csv. Flags describe the source only.
const SDK: &[(&str, &str, u32)] = &[
    ("getAppUidForSdkSandboxUid", "(I)I", 25),
    ("getElapsedCpuTime", "()J", 281),
    ("getExclusiveCores", "()[I", 281),
    ("getGidForName", "(Ljava/lang/String;)I", 281),
    ("getSdkSandboxUidForAppUid", "(I)I", 25),
    ("getStartElapsedRealtime", "()J", 9),
    ("getStartRequestedElapsedRealtime", "()J", 9),
    ("getStartRequestedUptimeMillis", "()J", 9),
    ("getStartUptimeMillis", "()J", 9),
    ("getThreadPriority", "(I)I", 281),
    ("getUidForName", "(Ljava/lang/String;)I", 281),
    ("is64Bit", "()Z", 25),
    ("isApplicationUid", "(I)Z", 9),
    ("isIsolated", "()Z", 25),
    ("isIsolatedUid", "(I)Z", 25),
    ("isSdkSandbox", "()Z", 25),
    ("isSdkSandboxUid", "(I)Z", 25),
    ("killProcess", "(I)V", 25),
    ("myPid", "()I", 25),
    ("myProcessName", "()Ljava/lang/String;", 9),
    ("myTid", "()I", 25),
    ("myUid", "()I", 25),
    ("myUserHandle", "()Landroid/os/UserHandle;", 9),
    ("sendSignal", "(II)V", 281),
    ("setThreadPriority", "(I)V", 281),
    ("setThreadPriority", "(II)V", 281),
    ("supportsProcesses", "()Z", 25),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { SDK } else { &[] })
        .iter()
        .map(|&(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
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
    if owner != OWNER {
        return Ok(false);
    }
    let Some(&(_, _, flags)) = SDK.iter().find(|&&(n, d, _)| (n, d) == (name, desc)) else {
        return Ok(false);
    };
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Process declaration".into(),
        ));
    }
    Ok(true)
}

fn uid(e: &Engine) -> Result<u32, Error> {
    e.application_uid
        .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::Word;
    let unavailable = || Error::JavaLinkingUnavailable(format!("Process.{name} unavailable"));
    let value = match (name, args) {
        ("myPid", []) => e.process_id,
        ("myTid", []) => e.current_tid,
        ("myUid", []) => uid(e)?,
        ("myUserHandle", []) => return e.application_user_handle().map(Returned::Reference),
        // This engine only executes AArch64 guests. Process.supportsProcesses returns true.
        ("is64Bit" | "supportsProcesses", []) => 1,
        ("getThreadPriority", [Word(tid)]) => i32::from(
            crate::pthread::nice(e, if *tid == 0 { e.current_tid } else { *tid })
                .ok_or_else(unavailable)?,
        ) as u32,
        ("isIsolated" | "isSdkSandbox", []) => classify(name, uid(e)?)?,
        (_, [Word(id)]) => classify(name, *id)?,
        // No sArgV0, zygote start times, NSS, affinity, signal or priority mutation backend.
        _ => return Err(unavailable()),
    };
    Ok(Returned::Word(value))
}

fn classify(name: &str, uid: u32) -> Result<u32, Error> {
    let app = uid as i32 % 100_000;
    let sandbox = (20_000..=29_999).contains(&app);
    let regular = (10_000..=19_999).contains(&app);
    match name {
        "isApplicationUid" => Ok(regular.into()),
        "isIsolated" | "isIsolatedUid" => Ok((app >= 90_000).into()),
        "isSdkSandbox" | "isSdkSandboxUid" => Ok(sandbox.into()),
        "getAppUidForSdkSandboxUid" if sandbox => Ok(uid - 10_000),
        "getSdkSandboxUidForAppUid" if regular => Ok(uid + 10_000),
        "getAppUidForSdkSandboxUid" | "getSdkSandboxUidForAppUid" => Err(Error::InvalidJavaMethod(
            "invalid UID for Process conversion".into(),
        )),
        _ => Err(Error::JavaLinkingUnavailable(format!(
            "Process.{name} unavailable"
        ))),
    }
}
