use super::super::file_jni_tests::call;
use crate::{
    java::{bootstrap::process, classes::State},
    jni, Engine, Error,
};

const OWNER: &str = "android/os/Process";
fn string(e: &mut Engine, s: &str) -> u64 {
    let p = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
    e.write(p, format!("{s}\0").as_bytes()).unwrap();
    p
}
fn lookup(e: &mut Engine, class: u64, n: &str, d: &str) -> u64 {
    let name = string(e, n);
    let desc = string(e, d);
    call(e, 113, &[class, name, desc])
}
#[test]
fn sdk_methods_use_guest_state_in_all_three_forms() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let owner = string(&mut e, OWNER);
    let class = call(&mut e, 6, &[owner]);
    assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
    let id = lookup(&mut e, class, "myUid", "()I");
    assert_ne!(id, 0);
    assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
    assert!(matches!(
        process::invoke(&mut e, "myUid", &[]),
        Err(Error::DeviceProfile(_))
    ));
    e.configure_application_uid(1_010_123).unwrap();
    let handle = e.application_user_handle().unwrap();
    e.process_id = 47;
    e.pthreads.main_nice = 7;
    let args = e.alloc_data(16, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    for (name, desc, slot, arg, expected) in [
        ("myPid", "()I", 129, 0, 47),
        ("myUid", "()I", 129, 0, 1_010_123),
        ("myTid", "()I", 129, 0, u64::from(e.current_tid)),
        ("myUserHandle", "()Landroid/os/UserHandle;", 114, 0, handle),
        ("is64Bit", "()Z", 117, 0, 1),
        ("supportsProcesses", "()Z", 117, 0, 1),
        ("getThreadPriority", "(I)I", 129, 47, 7),
        ("isIsolated", "()Z", 117, 0, 0),
        ("isSdkSandbox", "()Z", 117, 0, 0),
        ("isApplicationUid", "(I)Z", 117, 1_010_123, 1),
        ("isIsolatedUid", "(I)Z", 117, 190_001, 1),
        ("isSdkSandboxUid", "(I)Z", 117, 1_020_123, 1),
        (
            "getAppUidForSdkSandboxUid",
            "(I)I",
            129,
            1_020_123,
            1_010_123,
        ),
        (
            "getSdkSandboxUidForAppUid",
            "(I)I",
            129,
            1_010_123,
            1_020_123,
        ),
    ] {
        let id = lookup(&mut e, class, name, desc);
        assert_ne!(id, 0, "{name}");
        e.write_u64(args, arg).unwrap();
        e.write_u64(list, args).unwrap();
        for (offset, p) in [(0, arg), (1, list), (2, args)] {
            let result = call(&mut e, slot + offset, &[class, id, p]);
            let value = if slot == 114 {
                jni::resolve_reference(&e, result).unwrap()
            } else {
                result
            };
            assert_eq!(value, expected, "{name}");
        }
    }
}

#[test]
fn missing_backends_and_hidden_signatures_never_supply_values() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    for m in process::definitions(OWNER) {
        assert_ne!(
            lookup(&mut e, class, &m.name, &m.descriptor),
            0,
            "{}",
            m.name
        );
        if matches!(
            m.name.as_str(),
            "myProcessName"
                | "getElapsedCpuTime"
                | "getExclusiveCores"
                | "getGidForName"
                | "getUidForName"
                | "killProcess"
                | "sendSignal"
                | "setThreadPriority"
        ) || m.name.starts_with("getStart")
        {
            let args = vec![
                super::super::Register::Word(0);
                m.descriptor.split(')').next().unwrap().matches('I').count()
            ];
            assert!(matches!(
                process::invoke(&mut e, &m.name, &args),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
    }
    for (name, desc) in [
        ("getUidForPid", "(I)I"),
        ("getCurrentPid", "()I"),
        ("isIsolated", "(I)Z"),
        ("checkPid", "(I)V"),
        ("getProcessGroup", "(I)I"),
    ] {
        assert!(!process::declared(&e, OWNER, name, desc).unwrap());
    }
    let name = string(&mut e, "getUidForPid");
    let desc = string(&mut e, "(I)I");
    let env = jni::install_env(&mut e).unwrap().0;
    e.set_ret(env).unwrap();
    for (i, v) in [class, name, desc].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32 + 1), v).unwrap();
    }
    assert!(matches!(
        jni::guest_call(&mut e, 113),
        Err(Error::JavaMethodUnavailable { .. })
    ));
}

#[test]
fn process_constructor_and_static_constants_resolve() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let name = string(&mut e, "<init>");
    let desc = string(&mut e, "()V");
    let id = call(&mut e, 33, &[class, name, desc]);
    assert_ne!(id, 0);
    assert_ne!(call(&mut e, 28, &[class, id]), 0);
    let desc = string(&mut e, "I");
    for (field, value) in [("SYSTEM_UID", 1000), ("THREAD_PRIORITY_AUDIO", -16)] {
        let name = string(&mut e, field);
        let id = call(&mut e, 144, &[class, name, desc]);
        assert_ne!(id, 0);
        assert_eq!(call(&mut e, 150, &[class, id]) as i32, value);
    }
}
