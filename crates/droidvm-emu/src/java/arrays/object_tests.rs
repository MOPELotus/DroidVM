//! Android 16 ART, `runtime/jni/jni_internal.cc` object array operations.
use super::{allocate, descriptor, get_reference, put_reference};
use crate::java::{classes::State, constructors::throwable, types};
use crate::{jni, Engine, Error, RegisterARM64};

fn invoke(e: &mut Engine, slot: u32, x1: u64, x2: u64, x3: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, x1)?;
    e.uc.reg_write(RegisterARM64::X2, x2)?;
    e.uc.reg_write(RegisterARM64::X3, x3)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

#[test]
fn new_array_uses_w1_and_shares_the_fill_reference_across_slots() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let initial = e.new_string("one").unwrap();
    let other = e.new_string("one").unwrap();
    assert_ne!(initial, other);
    let array = invoke(&mut e, 172, 0xaaaa_bbbb_0000_0003, class, initial).unwrap();
    assert_eq!(descriptor(&e, array), Some("[Ljava/lang/String;"));
    assert_eq!(invoke(&mut e, 171, array, 0, 0).unwrap(), 3);
    for index in 0..3 {
        assert_eq!(invoke(&mut e, 173, array, index, 0).unwrap(), initial);
    }
    invoke(&mut e, 174, array, 0xabcd_1234_0000_0001, other).unwrap();
    assert_eq!(get_reference(&e, array, 1).unwrap(), other);
    assert_eq!(get_reference(&e, array, 2).unwrap(), initial);
    put_reference(&mut e, array, 0, 0).unwrap();
    assert_eq!(
        invoke(&mut e, 173, array, 0xffff_ffff_0000_0000, 0).unwrap(),
        0
    );
    invoke(&mut e, 174, array, 1, 0).unwrap();
    assert_eq!(get_reference(&e, array, 1).unwrap(), 0);
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn null_default_and_object_supertype_accept_mixed_references_in_both_directions() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/Object").unwrap();
    let array = invoke(&mut e, 172, 3, class, 0).unwrap();
    for index in 0..3 {
        assert_eq!(get_reference(&e, array, index).unwrap(), 0);
    }
    let text = e.new_string("sample").unwrap();
    let bytes = allocate(&mut e, "Caller", "[B", 1).unwrap();
    put_reference(&mut e, array, 1, text).unwrap();
    assert_eq!(invoke(&mut e, 173, array, 1, 0).unwrap(), text);
    invoke(&mut e, 174, array, 0, bytes).unwrap();
    invoke(&mut e, 174, array, 2, class).unwrap();
    assert_eq!(get_reference(&e, array, 0).unwrap(), bytes);
    assert_eq!(get_reference(&e, array, 2).unwrap(), class);
    let empty = invoke(&mut e, 172, 0, class, bytes).unwrap();
    assert_eq!(invoke(&mut e, 171, empty, 0, 0).unwrap(), 0);
    assert_eq!(invoke(&mut e, 173, empty, 0, 0).unwrap(), 0);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/ArrayIndexOutOfBoundsException")
    );
    jni::call(&mut e, 17).unwrap();
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn nonpublic_component_mirror_does_not_trigger_class_initialization() {
    let mut e = Engine::new().unwrap();
    let component = "java/lang/Integer$IntegerCache";
    let class = types::resolve(
        &mut e,
        "java/lang/Integer",
        "Ljava/lang/Integer$IntegerCache;",
    )
    .unwrap();
    assert_eq!(
        e.java_methods.classes[component].definition.access_flags & 1,
        0
    );
    assert_eq!(
        e.java_methods.classes[component].state,
        State::Uninitialized
    );
    let array = invoke(&mut e, 172, 2, class, 0).unwrap();
    assert_eq!(
        descriptor(&e, array),
        Some("[Ljava/lang/Integer$IntegerCache;")
    );
    assert_eq!(get_reference(&e, array, 0).unwrap(), 0);
    assert_eq!(
        e.java_methods.classes[component].state,
        State::Uninitialized
    );
}

#[test]
fn nested_primitive_arrays_require_the_exact_row_type() {
    let mut e = Engine::new().unwrap();
    let row = allocate(&mut e, "Caller", "[I", 2).unwrap();
    let other = allocate(&mut e, "Caller", "[I", 0).unwrap();
    let bytes = allocate(&mut e, "Caller", "[B", 2).unwrap();
    let row_class = invoke(&mut e, 31, row, 0, 0).unwrap();
    let matrix = invoke(&mut e, 172, 2, row_class, row).unwrap();
    assert_eq!(descriptor(&e, matrix), Some("[[I"));
    assert_eq!(invoke(&mut e, 173, matrix, 0, 0).unwrap(), row);
    invoke(&mut e, 174, matrix, 1, bytes).unwrap();
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/ArrayStoreException")
    );
    jni::call(&mut e, 16).unwrap();
    assert_eq!(
        crate::stdio::captured_stderr(&e),
        b"java.lang.ArrayStoreException: byte[] cannot be stored in an array of type int[][]\n"
    );
    jni::call(&mut e, 17).unwrap();
    assert_eq!(get_reference(&e, matrix, 1).unwrap(), row);
    invoke(&mut e, 174, matrix, 1, other).unwrap();
    assert_eq!(get_reference(&e, matrix, 1).unwrap(), other);
    assert!(invoke(&mut e, 172, 1, row_class, bytes).is_err());
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn invalid_lengths_component_handles_and_initial_values_are_rejected_even_when_empty() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let primitive = types::resolve(&mut e, "Caller", "I").unwrap();
    let void = types::resolve(&mut e, "Caller", "V").unwrap();
    let text = e.new_string("sample").unwrap();
    let wrong = allocate(&mut e, "Caller", "[I", 0).unwrap();
    for (length, component, value) in [
        (0x1234_5678_ffff_ffff, class, text),
        (1, 0, 0),
        (0, primitive, 0),
        (1, void, 0),
        (0, text, 0),
        (0, class, wrong),
        (1, class, wrong),
        (0, class, u64::MAX),
    ] {
        assert!(invoke(&mut e, 172, length, component, value).is_err());
        assert_eq!(jni::pending(&e), None);
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn invalid_access_preserves_existing_contents_and_pending_exception_identity() {
    let mut e = Engine::new().unwrap();
    let array = allocate(&mut e, "Caller", "[Ljava/lang/String;", 1).unwrap();
    let text = e.new_string("keep").unwrap();
    put_reference(&mut e, array, 0, text).unwrap();
    let bytes = allocate(&mut e, "Caller", "[B", 1).unwrap();
    for (target, index) in [(0, 0), (text, 0), (bytes, 0)] {
        assert!(invoke(&mut e, 173, target, index, 0).is_err());
        assert!(invoke(&mut e, 174, target, index, 0).is_err());
        assert_eq!(get_reference(&e, array, 0).unwrap(), text);
    }
    for slot in [173, 174] {
        for index in [1, 0x0000_0001_ffff_ffff, i32::MAX as u64] {
            // An incompatible value must not obscure the invalid index.
            e.set_ret(0x1234).unwrap();
            e.uc.reg_write(RegisterARM64::X1, array).unwrap();
            e.uc.reg_write(RegisterARM64::X2, index).unwrap();
            e.uc.reg_write(RegisterARM64::X3, bytes).unwrap();
            jni::call(&mut e, slot).unwrap();
            if slot == 173 {
                assert_eq!(e.reg(0).unwrap(), 0);
            }
            assert_eq!(
                e.pending_exception_class(),
                Some("java/lang/ArrayIndexOutOfBoundsException")
            );
            jni::call(&mut e, 16).unwrap();
            let message = format!(
                "java.lang.ArrayIndexOutOfBoundsException: length=1; index={}\n",
                index as i32
            );
            assert!(crate::stdio::captured_stderr(&e).ends_with(message.as_bytes()));
            jni::call(&mut e, 17).unwrap();
            assert_eq!(get_reference(&e, array, 0).unwrap(), text);
        }
    }
    assert!(invoke(&mut e, 174, array, 0, u64::MAX).is_err());
    assert_eq!(jni::pending(&e), None);
    invoke(&mut e, 174, array, 0, bytes).unwrap();
    jni::call(&mut e, 16).unwrap();
    assert!(crate::stdio::captured_stderr(&e).ends_with(b"java.lang.ArrayStoreException: byte[] cannot be stored in an array of type java.lang.String[]\n"));
    jni::call(&mut e, 17).unwrap();
    assert_eq!(get_reference(&e, array, 0).unwrap(), text);
    assert_eq!(jni::pending(&e), None);
    let original = throwable::no_such_method(&mut e, "earlier").unwrap();
    jni::raise(&mut e, original).unwrap();
    assert!(invoke(&mut e, 174, array, 0, bytes).is_err());
    assert_eq!(jni::pending(&e), Some(original));
    assert_eq!(get_reference(&e, array, 0).unwrap(), text);
}
