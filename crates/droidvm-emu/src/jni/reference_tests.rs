//! Android 16 ART `runtime/jni/jni_internal.cc` lines 829–916 and 2861–2911.
use crate::{jni, Engine, Error, RegisterARM64};

fn invoke(e: &mut Engine, slot: u32, first: u64, second: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, first)?;
    e.uc.reg_write(RegisterARM64::X2, second)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn unary(e: &mut Engine, slot: u32, arg: u64) -> u64 {
    invoke(e, slot, arg, 0).unwrap()
}

fn same(e: &mut Engine, first: u64, second: u64) {
    assert_ne!(first, second);
    assert_eq!(invoke(e, 24, first, second).unwrap(), 1);
    assert_eq!(invoke(e, 24, second, first).unwrap(), 1);
}

#[test]
fn null_has_invalid_reference_type_and_copies_remain_null() {
    let mut e = Engine::new().unwrap();
    for slot in [232, 21, 25] {
        assert_eq!(unary(&mut e, slot, 0), 0);
    }
    for slot in [22, 23] {
        unary(&mut e, slot, 0);
    }
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn distinct_local_and_global_handles_can_be_deleted_independently() {
    let mut e = Engine::new().unwrap();
    let object = e.new_string("same").unwrap();
    let local = unary(&mut e, 25, object);
    let global = unary(&mut e, 21, local);
    let other = unary(&mut e, 21, global);
    same(&mut e, object, local);
    same(&mut e, global, local);
    same(&mut e, global, other);
    assert_eq!(unary(&mut e, 232, local), 1);
    assert_eq!(unary(&mut e, 232, global), 2);
    unary(&mut e, 23, local);
    assert!(invoke(&mut e, 164, local, 0).is_err());
    assert_eq!(unary(&mut e, 164, global), 4);
    unary(&mut e, 22, global);
    assert!(invoke(&mut e, 164, global, 0).is_err());
    assert_eq!(unary(&mut e, 164, other), 4);
    unary(&mut e, 22, other);
    assert_eq!(unary(&mut e, 164, object), 4);
}

#[test]
fn inner_frame_cannot_delete_outer_local_and_survivor_moves_to_parent_frame() {
    let mut e = Engine::new().unwrap();
    let object = e.new_string("xyz").unwrap();
    assert_eq!(unary(&mut e, 19, 2), 0);
    let outer = unary(&mut e, 25, object);
    assert_eq!(unary(&mut e, 19, 2), 0);
    let inner = unary(&mut e, 25, outer);
    let sibling = unary(&mut e, 25, inner);
    let global = unary(&mut e, 21, inner);
    unary(&mut e, 23, outer);
    same(&mut e, outer, inner);
    let survivor = unary(&mut e, 20, inner);
    assert_ne!(survivor, inner);
    assert_eq!(unary(&mut e, 232, survivor), 1);
    same(&mut e, outer, survivor);
    for expired in [inner, sibling] {
        assert!(invoke(&mut e, 164, expired, 0).is_err());
    }
    assert_eq!(unary(&mut e, 20, 0), 0);
    for expired in [outer, survivor] {
        assert!(invoke(&mut e, 164, expired, 0).is_err());
    }
    same(&mut e, global, object);
    assert_eq!(unary(&mut e, 164, global), 3);
}

#[test]
fn frame_owns_jni_string_class_and_array_results() {
    let mut e = Engine::new().unwrap();
    let name = e.alloc_data(17, 8).unwrap();
    e.write(name, b"java/lang/String\0").unwrap();
    assert_eq!(unary(&mut e, 19, 4), 0);
    let string = unary(&mut e, 167, name);
    let requested = unary(&mut e, 6, name);
    let actual = unary(&mut e, 31, string);
    let array = unary(&mut e, 176, 3);
    for local in [string, requested, actual, array] {
        assert_eq!(unary(&mut e, 232, local), 1);
    }
    same(&mut e, requested, actual);
    assert_eq!(unary(&mut e, 164, string), 16);
    assert_eq!(unary(&mut e, 171, array), 3);
    assert_eq!(unary(&mut e, 20, 0), 0);
    for (slot, handle) in [(164, string), (10, requested), (10, actual), (171, array)] {
        assert!(invoke(&mut e, slot, handle, 0).is_err());
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn capacity_uses_signed_w1_and_failed_push_does_not_install_a_frame() {
    let mut e = Engine::new().unwrap();
    let object = e.new_string("x").unwrap();
    let error = u64::from(u32::MAX);
    for capacity in [0, 0xffff_ffff_0000_0003] {
        assert_eq!(unary(&mut e, 26, capacity), 0);
        assert_eq!(unary(&mut e, 19, capacity), 0);
        let local = unary(&mut e, 25, object);
        for invalid in [0x8000_0000, u64::MAX] {
            assert_eq!(unary(&mut e, 26, invalid), error);
            assert_eq!(unary(&mut e, 19, invalid), error);
        }
        assert_eq!(unary(&mut e, 164, local), 1);
        assert_eq!(unary(&mut e, 20, 0), 0);
        assert!(invoke(&mut e, 164, local, 0).is_err());
    }
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn thread_local_handles_are_isolated_while_global_deletion_is_visible_to_both() {
    let mut e = Engine::new().unwrap();
    let main = e.current_tid;
    let object = e.new_string("old").unwrap();
    let local = unary(&mut e, 25, object);
    let global = unary(&mut e, 21, object);
    e.current_tid = main + 1;
    assert!(invoke(&mut e, 164, local, 0).is_err());
    assert_eq!(unary(&mut e, 164, global), 3);
    let child = unary(&mut e, 25, global);
    same(&mut e, global, child);
    unary(&mut e, 22, global);
    assert_eq!(unary(&mut e, 164, child), 3);
    e.current_tid = main;
    assert!(invoke(&mut e, 164, global, 0).is_err());
    assert!(invoke(&mut e, 164, child, 0).is_err());
    assert_eq!(unary(&mut e, 164, local), 3);
}

#[test]
fn arrays_retain_object_identity_after_the_initial_and_store_handles_expire() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("first").unwrap();
    let next = e.new_string("next").unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    unary(&mut e, 19, 3);
    let component = unary(&mut e, 21, class);
    let initial = unary(&mut e, 25, text);
    e.uc.reg_write(RegisterARM64::X3, initial).unwrap();
    let array = invoke(&mut e, 172, 2, component).unwrap();
    assert_eq!(e.reg(2).unwrap(), component);
    assert_eq!(e.reg(3).unwrap(), initial);
    unary(&mut e, 23, initial);
    unary(&mut e, 22, component);
    let stored = unary(&mut e, 21, next);
    e.uc.reg_write(RegisterARM64::X3, stored).unwrap();
    invoke(&mut e, 174, array, 1).unwrap();
    unary(&mut e, 22, stored);
    let saved = unary(&mut e, 20, array);
    unary(&mut e, 19, 2);
    for (index, expected) in [(0, text), (1, next)] {
        let got = invoke(&mut e, 173, saved, index).unwrap();
        same(&mut e, got, expected);
        assert_ne!(got, expected);
    }
    unary(&mut e, 20, 0);
    assert_eq!(unary(&mut e, 171, saved), 2);
}

#[test]
fn failed_capacity_requests_never_discard_the_enclosing_frame() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("outer").unwrap();
    unary(&mut e, 19, 1);
    let local = unary(&mut e, 25, text);
    for slot in [19, 26] {
        assert!(matches!(
            invoke(&mut e, slot, i32::MAX as u64, 0),
            Err(Error::Allocation(_))
        ));
        assert_eq!(unary(&mut e, 164, local), 5);
    }
    unary(&mut e, 20, 0);
    assert!(invoke(&mut e, 164, local, 0).is_err());
    assert!(invoke(&mut e, 20, 0, 0).is_err());
}

#[test]
fn exception_occurrence_owns_a_local_independent_of_the_pending_throwable() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("missing").unwrap();
    let class = e.intern_class("java/lang/Object").unwrap();
    let name = e.alloc_data(10, 8).unwrap();
    e.write(name, b"missing\0I\0").unwrap();
    unary(&mut e, 19, 1);
    e.uc.reg_write(RegisterARM64::X3, name + 8).unwrap();
    assert_eq!(invoke(&mut e, 94, class, name).unwrap(), 0);
    let exception = jni::pending(&e).unwrap();
    let first = unary(&mut e, 15, 0);
    assert_ne!(first, exception);
    unary(&mut e, 23, first);
    assert_eq!(jni::pending(&e), Some(exception));
    let second = unary(&mut e, 15, 0);
    unary(&mut e, 17, 0);
    same(&mut e, second, exception);
    assert_eq!(invoke(&mut e, 24, second, text).unwrap(), 0);
    unary(&mut e, 20, 0);
    assert!(invoke(&mut e, 24, second, exception).is_err());
}
