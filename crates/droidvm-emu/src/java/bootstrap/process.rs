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
    // Android 16 Process.java:696-710 returns the start-time snapshots set by
    // setStartTimes. In this VM the first explicit clock snapshot marks startup.
    if matches!(name, "getStartUptimeMillis" | "getStartElapsedRealtime") && args.is_empty() {
        let start = e.process_start_monotonic.ok_or_else(|| {
            Error::Clock("Process start time requires Engine::configure_clock".into())
        })?;
        let millis = i64::try_from(start.as_millis())
            .map_err(|_| Error::Clock("process start time exceeds jlong".into()))?;
        return Ok(Returned::Wide(millis as u64));
    }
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
        ("setThreadPriority", [Word(priority)]) => {
            let tid = e.current_tid;
            set_thread_priority(e, tid, *priority as i32)?;
            return Ok(Returned::Void);
        }
        ("setThreadPriority", [Word(tid), Word(priority)]) => {
            set_thread_priority(e, *tid, *priority as i32)?;
            return Ok(Returned::Void);
        }
        ("isIsolated" | "isSdkSandbox", []) => classify(name, uid(e)?)?,
        (_, [Word(id)]) => classify(name, *id)?,
        // No sArgV0, zygote start times, NSS, affinity, signal or priority mutation backend.
        _ => return Err(unavailable()),
    };
    Ok(Returned::Word(value))
}

fn set_thread_priority(e: &mut Engine, tid: u32, priority: i32) -> Result<(), Error> {
    use crate::java::constructors::throwable;
    // Android 16 Process.java:958-974 accepts Linux nice values and reports
    // invalid ranges and inaccessible task IDs as guest exceptions.
    if !(-20..=19).contains(&priority) {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "priority must be between -20 and 19")?,
        });
    }
    if !crate::pthread::set_nice(
        e,
        if tid == 0 { e.current_tid } else { tid },
        priority as i8,
    ) {
        let text = e.new_string(&format!("Invalid thread id: {tid}"))?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/SecurityException", text)?,
        });
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::Register;
    use std::time::Duration;

    #[test]
    fn process_start_times_use_the_first_explicit_guest_monotonic_snapshot() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            invoke(&mut e, "getStartUptimeMillis", &[]),
            Err(Error::Clock(_))
        ));
        e.configure_clock(Duration::from_secs(100), Duration::from_millis(1234))
            .unwrap();
        e.configure_clock(Duration::from_secs(101), Duration::from_millis(2345))
            .unwrap();
        for name in ["getStartUptimeMillis", "getStartElapsedRealtime"] {
            assert_eq!(invoke(&mut e, name, &[]).unwrap(), Returned::Wide(1234));
        }
    }

    #[test]
    fn process_thread_priority_overloads_update_only_the_requested_guest_task() {
        let mut e = Engine::new().unwrap();
        let tid = e.current_tid;
        assert_eq!(
            invoke(&mut e, "setThreadPriority", &[Register::Word(10)]).unwrap(),
            Returned::Void
        );
        assert_eq!(crate::pthread::nice(&e, tid), Some(10));
        assert_eq!(
            invoke(
                &mut e,
                "setThreadPriority",
                &[Register::Word(tid), Register::Word((-4_i32) as u32)]
            )
            .unwrap(),
            Returned::Void
        );
        assert_eq!(crate::pthread::nice(&e, tid), Some(-4));
        assert!(matches!(
            invoke(
                &mut e,
                "setThreadPriority",
                &[Register::Word(999_999), Register::Word(2)]
            ),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
