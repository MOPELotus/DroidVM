//! Compare object identities through the Android 16 `JNIEnv` table.
use crate::{jni, Engine, Error, RegisterARM64};

fn attached() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let (env, _) = jni::install_env(&mut e).unwrap();
    (e, env)
}

fn invoke(e: &mut Engine, env: u64, slot: u32, a: u64, b: u64) -> Result<u64, Error> {
    e.set_ret(env)?;
    e.uc.reg_write(RegisterARM64::X1, a)?;
    e.uc.reg_write(RegisterARM64::X2, b)?;
    jni::validate_env(e)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn check(e: &mut Engine, env: u64, left: u64, right: u64, expected: bool) {
    let cursor = e.objects.next;
    for (a, b) in [(left, right), (right, left)] {
        assert_eq!(invoke(e, env, 24, a, b).unwrap(), u64::from(expected));
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn null_compares_equal_only_to_null_or_a_copy_of_null() {
    let (mut e, env) = attached();
    let empty = e.new_string("").unwrap();
    check(&mut e, env, 0, 0, true);
    check(&mut e, env, 0, empty, false);
    for slot in [21, 25] {
        let copy = invoke(&mut e, env, slot, 0, 0).unwrap();
        check(&mut e, env, copy, 0, true);
    }
}

#[test]
fn string_contents_do_not_affect_identity_or_local_and_global_copies() {
    let (mut e, env) = attached();
    let first = e.new_string("text").unwrap();
    let second = e.new_string("text").unwrap();
    check(&mut e, env, first, second, false);
    let global = invoke(&mut e, env, 21, first, 0).unwrap();
    let local = invoke(&mut e, env, 25, global, 0).unwrap();
    check(&mut e, env, first, global, true);
    check(&mut e, env, global, local, true);
    let canonical = e.intern_string_object(first).unwrap();
    let interned = e.intern_string_object(second).unwrap();
    check(&mut e, env, canonical, interned, true);
    check(&mut e, env, first, second, false);
}

#[test]
fn arrays_and_their_class_mirrors_have_separate_identities() {
    let (mut e, env) = attached();
    let first = invoke(&mut e, env, 176, 3, 0).unwrap();
    let second = invoke(&mut e, env, 176, 3, 0).unwrap();
    let class = invoke(&mut e, env, 31, first, 0).unwrap();
    let other_class = invoke(&mut e, env, 31, second, 0).unwrap();
    check(&mut e, env, first, first, true);
    check(&mut e, env, first, second, false);
    check(&mut e, env, first, class, false);
    check(&mut e, env, class, other_class, true);
}

#[test]
fn raw_guest_addresses_and_method_ids_are_not_object_references() {
    let (mut e, env) = attached();
    let class = e.intern_class("java/lang/String").unwrap();
    let name = e.alloc_data(11, 8).unwrap();
    e.write(name, b"<init>\0()V\0").unwrap();
    e.uc.reg_write(RegisterARM64::X3, name + 7).unwrap();
    let method = invoke(&mut e, env, 33, class, name).unwrap();
    assert_ne!(method, 0);
    let raw = e.new_object(0).unwrap();
    let cursor = e.objects.next;
    for invalid in [env, name, raw, method, class + 1, u64::MAX] {
        for (a, b) in [(invalid, class), (0, invalid), (invalid, invalid)] {
            assert!(matches!(
                invoke(&mut e, env, 24, a, b),
                Err(Error::InvalidJavaObject(_))
            ));
        }
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(jni::pending(&e), None);
    check(&mut e, env, class, class, true);
}

#[test]
fn class_and_length_queries_preserve_pending_exception_until_clear() {
    let (mut e, env) = attached();
    let array = invoke(&mut e, env, 176, 3, 0).unwrap();
    let local = invoke(&mut e, env, 25, array, 0).unwrap();
    let class = e.intern_class("java/lang/NoSuchMethodError").unwrap();
    assert_eq!(invoke(&mut e, env, 14, class, 0).unwrap(), 0);
    let thrown = jni::pending(&e).unwrap();
    let cursor = e.objects.next;
    for slot in [31, 171] {
        assert!(matches!(
            invoke(&mut e, env, slot, local, 0),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(thrown));
        assert_eq!(e.objects.next, cursor);
        assert_eq!(e.reg(1).unwrap(), local);
    }
    invoke(&mut e, env, 17, 0, 0).unwrap();
    assert_eq!(invoke(&mut e, env, 171, local, 0).unwrap(), 3);
    let array_class = invoke(&mut e, env, 31, local, 0).unwrap();
    assert_eq!(array_class, e.intern_class("[B").unwrap());
}
