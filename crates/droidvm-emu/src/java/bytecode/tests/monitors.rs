//! Explicit DEX monitor instructions over the same objects held by JNI.
use super::*;
use crate::java::{constructors::throwable, source::Source, values::Value};
use crate::{jni, Engine, RegisterARM64};
use droidvm_apk::dex::{ExceptionTable, Handler, TryRange};

fn fixture() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    let peer = jni::start_main(&mut e).unwrap();
    assert_eq!(word(&e, peer), 0);
    (e, peer)
}

fn word(e: &Engine, object: u64) -> u32 {
    let key = (
        "java/lang/Object".into(),
        "shadow$_monitor_".into(),
        "I".into(),
    );
    let Value::Int(value) = e.java_instances.values[&object].fields[&key] else {
        panic!("expected ART lock word");
    };
    value as u32
}

fn jni_lock(e: &mut Engine, slot: u32, object: u64) {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::call(e, slot).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(jni::pending(e), None);
}

// Replace the fixture's method table with a field reference. A synthetic
// method on Object can read its private lock word while both entries are held.
fn lock_field_source() -> Source {
    let mut bytes = crate::java::tests::minimal_dex();
    for (index, name) in [(0, "I"), (3, "shadow$_monitor_")] {
        let offset = bytes.len() as u32;
        bytes[112 + 4 * index..116 + 4 * index].copy_from_slice(&offset.to_le_bytes());
        bytes.push(name.len() as u8);
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    bytes[80..84].copy_from_slice(&1u32.to_le_bytes());
    bytes[84..88].copy_from_slice(&152u32.to_le_bytes());
    bytes[88..104].fill(0);
    // Type 1 = Object, type 0 = int, string 3 = shadow$_monitor_.
    bytes[152..160].copy_from_slice(&[1, 0, 0, 0, 3, 0, 0, 0]);
    let length = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&length.to_le_bytes());
    Source::from_bytes("monitor.dex".into(), bytes).unwrap()
}

#[test]
fn aliases_reenter_one_monitor_and_preserve_existing_jni_recursion() {
    let (mut e, lock) = fixture();
    let source = lock_field_source();
    let body = ordinary(
        "(Ljava/lang/Object;)I",
        3,
        1,
        &[
            0x021d, // monitor-enter v2
            0x2007, // move-object v0, v2
            0x001d, // monitor-enter v0
            0x2152, 0, // iget v1, v2, field@0
            0x001e, 0x021e, // monitor-exit v0, v2
            0x010f, // return v1
        ],
    );
    let id = jni::thin_lock_id(&e).unwrap();
    for depth in [0, 2] {
        for _ in 0..depth {
            jni_lock(&mut e, 217, lock);
        }
        let before = word(&e, lock);
        let result = execute_static(
            "java/lang/Object",
            &body,
            Some(&source),
            &[Register::Reference(lock)],
            Some(&mut e),
        )
        .unwrap();
        assert_eq!(result, Returned::Word(id | ((depth + 1) << 16)));
        assert_eq!(word(&e, lock), before);
        for _ in 0..depth {
            jni_lock(&mut e, 218, lock);
        }
        assert_eq!(word(&e, lock), 0);
    }
}

#[test]
fn invalid_exits_and_abandoned_entries_cannot_consume_or_leak_jni_locks() {
    let (mut e, lock) = fixture();
    let other = throwable::no_such_method(&mut e, "other").unwrap();
    jni_lock(&mut e, 217, lock);
    jni_lock(&mut e, 217, lock);
    let before = word(&e, lock);
    for units in [
        &[0x011e, 0x000e][..],                     // unowned monitor
        &[0x001e, 0x000e],                         // only JNI owns this entry
        &[0x001d, 0x011e, 0x000e],                 // wrong object
        &[0x001d, 0x001e, 0x001e, 0x000e],         // one exit too many
        &[0x001d, 0x011d, 0x000e],                 // return while holding two locks
        &[0x001d, 0x011d, 0x001d, 0x0307, 0x000e], // invalid move destination
    ] {
        let body = ordinary("(Ljava/lang/Object;Ljava/lang/Object;)V", 2, 2, units);
        let args = [Register::Reference(lock), Register::Reference(other)];
        assert!(
            execute_static("Example", &body, None, &args, Some(&mut e)).is_err(),
            "{units:x?}"
        );
        assert_eq!(word(&e, lock), before, "{units:x?}");
        assert_eq!(word(&e, other), 0, "{units:x?}");
        assert_eq!(e.java_methods.execution_depth, 0);
    }
    jni_lock(&mut e, 218, lock);
    assert_eq!(word(&e, lock), jni::thin_lock_id(&e).unwrap());
    jni_lock(&mut e, 218, lock);
    assert_eq!(word(&e, lock), 0);
}

#[test]
fn catch_all_releases_the_dex_entry_and_rethrows_the_original_exception() {
    let (mut e, lock) = fixture();
    let thrown = throwable::no_such_method(&mut e, "example").unwrap();
    jni_lock(&mut e, 217, lock);
    let before = word(&e, lock);
    let mut body = ordinary(
        "(Ljava/lang/Object;Ljava/lang/Throwable;)V",
        3,
        2,
        &[
            0x011d, // monitor-enter v1
            0x0227, // throw v2
            0x000d, // move-exception v0
            0x011e, // monitor-exit v1
            0x0027, // throw v0
        ],
    );
    let code = body.code.as_mut().unwrap();
    code.tries = 1;
    code.exceptions = Some(ExceptionTable {
        ranges: vec![TryRange {
            start: 1,
            end: 2,
            handler: 0,
        }],
        handlers: vec![Handler {
            typed: vec![],
            catch_all: Some(2),
        }],
    });
    let args = [Register::Reference(lock), Register::Reference(thrown)];
    assert!(matches!(
        execute_static("Example", &body, None, &args, Some(&mut e)),
        Err(Error::UncaughtJavaException { object }) if object == thrown
    ));
    assert_eq!(e.java_methods.execution_steps, 5);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(word(&e, lock), before);
    jni_lock(&mut e, 218, lock);
    assert_eq!(word(&e, lock), 0);
}

#[test]
fn callee_cannot_exit_the_callers_lock_even_if_it_reenters_afterwards() {
    for (enter, exit, valid) in [(0x001d, 0x001e, true), (0x001e, 0x001d, false)] {
        let (mut e, _) = fixture();
        let lock = throwable::no_such_method(&mut e, "lock").unwrap();
        let parameter = "Ljava/lang/Throwable;";
        let descriptor = "(Ljava/lang/Throwable;)Ljava/lang/Throwable;";
        let source = invocation_result_source(parameter, true);
        let nested = ordinary(descriptor, 1, 1, &[enter, exit, 0x0011]);
        install_static_method(&mut e, nested, invocation_result_source(parameter, true));
        let mut caller = ordinary(descriptor, 1, 1, &[0x001d, 0x1071, 0, 0, 0x001e, 0x0011]);
        caller.code.as_mut().unwrap().outgoing = 1;
        let result = execute_static(
            "Example",
            &caller,
            Some(&source),
            &[Register::Reference(lock)],
            Some(&mut e),
        );
        if valid {
            assert_eq!(result.unwrap(), Returned::Reference(lock));
        } else {
            assert!(matches!(result, Err(Error::InvalidJavaMethod(_))));
        }
        assert_eq!(word(&e, lock), 0);
        assert_eq!(e.java_methods.execution_depth, 0);
    }
}

#[test]
fn declared_synchronized_only_locks_at_explicit_instructions() {
    let (mut e, receiver) = fixture();
    let source = lock_field_source();
    let id = jni::thin_lock_id(&e).unwrap();
    for (units, expected) in [
        (&[0x1052, 0, 0x000f][..], 0),
        (&[0x011d, 0x1052, 0, 0x011e, 0x000f], id),
    ] {
        let mut body = ordinary("()I", 2, 1, units);
        for flags in [0x20001, 0x21, 0x20021] {
            body.access_flags = flags;
            let frame = prepare_frame(
                Cow::Borrowed("java/lang/Object"),
                MethodRef::Borrowed(&body),
                Some(SourceRef::Borrowed(&source)),
                &[Register::Reference(receiver)],
                Some(&mut e),
                false,
            );
            if flags & 0x20 == 0 {
                assert_eq!(
                    frame.unwrap().run_with_engine(Some(&mut e)).unwrap(),
                    Returned::Word(expected)
                );
            } else {
                assert!(matches!(
                    frame,
                    Err(Error::JavaBytecodeExecutionUnavailable { .. })
                ));
            }
            assert_eq!(word(&e, receiver), 0);
        }
    }
}

#[test]
fn foreign_monitor_contention_unwinds_only_the_current_dex_entries() {
    let (mut e, foreign) = fixture();
    jni_lock(&mut e, 217, foreign);
    let owner = word(&e, foreign);
    crate::java::monitor_tests::attach_child(&mut e, 0);
    assert_ne!(jni::thin_lock_id(&e).unwrap(), owner);
    let local = throwable::no_such_method(&mut e, "local").unwrap();
    jni_lock(&mut e, 217, local);
    let before = word(&e, local);
    let body = ordinary(
        "(Ljava/lang/Object;Ljava/lang/Object;)V",
        2,
        2,
        &[0x001d, 0x011d, 0x011e, 0x001e, 0x000e],
    );
    let args = [Register::Reference(local), Register::Reference(foreign)];
    assert!(matches!(
        execute_static("Example", &body, None, &args, Some(&mut e)),
        Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("frame suspension")
    ));
    assert_eq!(e.java_methods.execution_steps, 2);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(word(&e, local), before);
    assert_eq!(word(&e, foreign), owner);
    jni_lock(&mut e, 218, local);
    assert_eq!(word(&e, local), 0);
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    jni_lock(&mut e, 218, foreign);
    assert_eq!(word(&e, foreign), 0);
}
