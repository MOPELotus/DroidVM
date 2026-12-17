// Exercise local reference lifetime across actual AArch64 JNI_OnLoad entries.
use crate::{jni, Engine, Error, Module, RegisterARM64};

fn invoke(slot: u32, argument: u32) -> [u32; 5] {
    [
        0xf940_0be0,                // ldr x0, [sp, #16] (JNIEnv*)
        0xf940_0008,                // ldr x8, [x0]
        0xf940_0108 | (slot << 10), // ldr x8, [x8, #slot * 8]
        argument,                   // set x1
        0xd63f_0100,                // blr x8
    ]
}

fn get_env() -> Vec<u32> {
    vec![
        0xa9be_7bfd, // stp x29, x30, [sp, #-32]!
        0xf940_0008, // ldr x8, [x0]
        0xf940_1908, // ldr x8, [x8, #48] (JavaVM::GetEnv)
        0x9100_43e1, // add x1, sp, #16
        0xd280_00c2, // mov x2, #6
        0xf2a0_0022, // movk x2, #1, lsl #16
        0xd63f_0100, // blr x8
    ]
}

fn entry(e: &mut Engine, nested: bool, fault: bool) -> [u64; 3] {
    let input = e.alloc_data(5, 8).unwrap();
    e.write(input, b"test\0").unwrap();
    let out = e.alloc_data(40, 8).unwrap();
    e.write(out, &[0xff; 40]).unwrap();
    e.uc.reg_write(RegisterARM64::X19, input).unwrap();
    e.uc.reg_write(RegisterARM64::X20, out).unwrap();

    let mut words = get_env();
    words.extend(invoke(167, 0xaa13_03e1)); // NewStringUTF(x19)
    words.push(0xf900_0280); // str x0, [x20]
    words.extend(invoke(21, 0xf940_0281)); // NewGlobalRef([x20])
    words.push(0xf900_0680); // str x0, [x20, #8]
    if nested {
        // Deliberately leave this frame open when the native entry finishes.
        words.extend(invoke(19, 0xd280_0081)); // PushLocalFrame(4)
        words.push(0xf900_1280); // str x0, [x20, #32]
    }
    words.extend(invoke(25, 0xf940_0681)); // NewLocalRef([x20, #8])
    words.push(0xf900_0a80); // str x0, [x20, #16]
    words.extend(invoke(164, 0xf940_0a81)); // GetStringLength([x20, #16])
    words.push(0xf900_0e80); // str x0, [x20, #24]
    if fault {
        words.extend([0xd280_0008, 0xd63f_0100]); // blr to unmapped address zero
    }
    words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c2_7bfd, 0xd65f_03c0]); // JNI 1.6
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    let result = e.run_onload(&Module {
        name: "references.so".into(),
        base,
        size: words.len() as u64 * 4,
    });
    if fault {
        assert!(matches!(result, Err(Error::Execution { pc: 0, .. })));
    } else {
        result.unwrap();
    }
    if nested {
        assert_eq!(e.read_u64(out + 32).unwrap(), 0);
    }
    assert_eq!(e.read_u64(out + 24).unwrap(), 4);
    [0, 8, 16].map(|offset| e.read_u64(out + offset).unwrap())
}

fn call(e: &mut Engine, slot: u32, handle: u64) -> Result<u64, Error> {
    let (env, _) = jni::install_env(e)?;
    e.set_ret(env)?;
    e.uc.reg_write(RegisterARM64::X1, handle)?;
    jni::validate_env(e)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn check_lifetime(e: &mut Engine, [original, global, local]: [u64; 3]) {
    assert_eq!(call(e, 164, global).unwrap(), 4);
    for expired in [original, local] {
        assert_ne!(expired, 0);
        assert_ne!(expired, u64::MAX);
        assert!(call(e, 164, expired).is_err());
    }
    assert_eq!(call(e, 164, global).unwrap(), 4);
}

#[test]
fn local_handles_expire_on_return_and_globals_survive_another_entry() {
    let mut e = Engine::new().unwrap();
    let first = entry(&mut e, false, false);
    check_lifetime(&mut e, first);
    let second = entry(&mut e, true, false);
    check_lifetime(&mut e, first);
    check_lifetime(&mut e, second);
    for handles in [first, second] {
        call(&mut e, 22, handles[1]).unwrap();
        assert!(call(&mut e, 164, handles[1]).is_err());
    }
}

#[test]
fn guest_fault_unwinds_implicit_and_unpopped_explicit_frames() {
    let mut e = Engine::new().unwrap();
    let handles = entry(&mut e, true, true);
    check_lifetime(&mut e, handles);
    call(&mut e, 22, handles[1]).unwrap();
    assert!(call(&mut e, 164, handles[1]).is_err());
}

#[test]
fn native_throw_new_survives_local_cleanup_and_only_clear_allows_onload_success() {
    for clear in [false, true] {
        let mut e = Engine::new().unwrap();
        let name = b"java/lang/ArrayStoreException\0";
        let input = e.alloc_data(name.len() as u64, 8).unwrap();
        e.write(input, name).unwrap();
        let message = e.alloc_data(6, 8).unwrap();
        e.write(message, b"store\0").unwrap();
        let out = e.alloc_data(40, 8).unwrap();
        e.write(out, &[0xff; 40]).unwrap();
        e.uc.reg_write(RegisterARM64::X19, input).unwrap();
        e.uc.reg_write(RegisterARM64::X20, out).unwrap();
        e.uc.reg_write(RegisterARM64::X21, message).unwrap();

        let mut words = get_env();
        words.extend(invoke(6, 0xaa13_03e1)); // FindClass(x19)
        words.push(0xf900_0280); // str x0, [x20]
        words.push(0xaa15_03e2); // mov x2, x21
        words.extend(invoke(14, 0xf940_0281)); // ThrowNew([x20], x21)
        words.push(0xf900_0680);
        words.extend(invoke(228, 0xd503_201f)); // ExceptionCheck
        words.push(0xf900_0a80);
        words.extend(invoke(15, 0xd503_201f)); // ExceptionOccurred
        words.push(0xf900_0e80);
        words.extend(invoke(16, 0xd503_201f)); // ExceptionDescribe
        if clear {
            words.extend(invoke(17, 0xd503_201f)); // ExceptionClear
        }
        words.extend(invoke(228, 0xd503_201f));
        words.push(0xf900_1280);
        words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c2_7bfd, 0xd65f_03c0]);
        let base = e.words_stub(&words).unwrap();
        e.export("JNI_OnLoad", base);
        let result = e.run_onload(&Module {
            name: "exceptions.so".into(),
            base,
            size: words.len() as u64 * 4,
        });
        if clear {
            result.unwrap();
            assert_eq!(jni::pending(&e), None);
        } else {
            let pending = jni::pending(&e).unwrap();
            assert!(
                matches!(result, Err(Error::UncaughtJavaException { object }) if object == pending)
            );
            assert_eq!(
                e.pending_exception_class(),
                Some("java/lang/ArrayStoreException")
            );
        }
        assert_eq!(e.read_u64(out + 8).unwrap(), 0);
        assert_eq!(e.read_u64(out + 16).unwrap(), 1);
        assert_eq!(e.read_u64(out + 32).unwrap(), u64::from(!clear));
        assert_eq!(
            crate::stdio::captured_stderr(&e),
            b"java.lang.ArrayStoreException: store\n"
        );
        for offset in [0, 24] {
            let local = e.read_u64(out + offset).unwrap();
            assert_ne!(local, 0);
            assert_ne!(local, u64::MAX);
            assert!(jni::resolve_reference(&e, local).is_err());
        }
    }
}

#[test]
fn guest_monitor_aliases_and_extra_exit_reach_the_jni_table() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let name = b"java/lang/String\0";
    let input = e.alloc_data(name.len() as u64, 8).unwrap();
    e.write(input, name).unwrap();
    let out = e.alloc_data(80, 8).unwrap();
    e.write(out, &[0xa5; 80]).unwrap();
    e.uc.reg_write(RegisterARM64::X19, input).unwrap();
    e.uc.reg_write(RegisterARM64::X20, out).unwrap();
    let mut words = get_env();
    words.extend(invoke(6, 0xaa13_03e1)); // FindClass(x19)
    words.push(0xf900_0280); // str x0, [x20]
    let local = 0xf940_0281; // ldr x1, [x20]
    let global = 0xf940_0681; // ldr x1, [x20, #8]
    let nop = 0xd503_201f;
    for (offset, (slot, arg)) in [
        (21, local),
        (217, local),
        (217, global),
        (218, local),
        (218, global),
        (218, global),
        (228, nop),
        (15, nop),
    ]
    .into_iter()
    .enumerate()
    {
        words.extend(invoke(slot, arg));
        words.push(0xf900_0280 | (((offset + 1) as u32) << 10)); // str x0, [x20, #imm]
    }
    words.extend(invoke(16, nop)); // ExceptionDescribe
    words.extend(invoke(17, nop)); // ExceptionClear
    words.extend(invoke(228, nop));
    words.push(0xf900_2680); // str x0, [x20, #72]
    words.extend(invoke(22, global)); // DeleteGlobalRef
    words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c2_7bfd, 0xd65f_03c0]);
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "monitor-table.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    for offset in [16, 24, 32, 40, 72] {
        assert_eq!(e.read_u64(out + offset).unwrap(), 0);
    }
    assert_eq!(e.read_u64(out + 48).unwrap(), u64::from(u32::MAX));
    assert_eq!(e.read_u64(out + 56).unwrap(), 1);
    assert!(crate::stdio::captured_stderr(&e).starts_with(
        b"java.lang.IllegalMonitorStateException: unlock of unowned monitor on object of type 'java.lang.Class<java.lang.String>'"
    ));
    assert_eq!(jni::pending(&e), None);
    for offset in [0, 8, 64] {
        let expired = e.read_u64(out + offset).unwrap();
        assert_ne!(expired, 0);
        assert_ne!(expired, 0xa5a5_a5a5_a5a5_a5a5);
        assert!(jni::resolve_reference(&e, expired).is_err());
    }
}
