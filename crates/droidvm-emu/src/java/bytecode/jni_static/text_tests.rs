//! Android 16 TextUtils.java:595–597, called through the ARM64 JNI table.
use crate::java::classes::State;
use crate::{jni, Engine, RegisterARM64};

fn dispatch(e: &mut Engine, slot: u32, class: u64, method: u64, argument: u64) -> u64 {
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    e.uc.reg_write(RegisterARM64::X3, argument).unwrap();
    e.set_ret(u64::MAX).unwrap();
    jni::call(e, slot).unwrap();
    assert_eq!(jni::pending(e), None);
    e.reg(0).unwrap()
}

#[test]
fn text_utils_is_empty_uses_java_length_for_direct_va_list_and_jvalue() {
    const OWNER: &str = "android/text/TextUtils";
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let lookup = b"isEmpty\0(Ljava/lang/CharSequence;)Z\0";
    let name = e.alloc_data(lookup.len() as u64, 8).unwrap();
    e.write(name, lookup).unwrap();
    let descriptor = name + b"isEmpty\0".len() as u64;
    let method = dispatch(&mut e, 113, class, name, descriptor);
    assert_ne!(method, 0);
    assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
    assert_eq!(dispatch(&mut e, 113, class, name, descriptor), method);

    // Stack-only AArch64 va_list and jvalue[] share the same argument word.
    let args = e.alloc_data(8, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    let original = e.read(list, 32).unwrap();
    for (input, expected) in [
        (None, 1),
        (Some(""), 1),
        (Some("\0"), 0),
        (Some(" "), 0),
        (Some("\u{1f642}"), 0),
    ] {
        let string = input.map_or(0, |s| e.new_string(s).unwrap());
        e.write_u64(args, string).unwrap();
        for (slot, arg) in [(117, string), (118, list), (119, args)] {
            assert_eq!(
                dispatch(&mut e, slot, class, method, arg),
                expected,
                "slot {slot}, input {input:?}"
            );
            assert_eq!(e.read(list, 32).unwrap(), original);
            assert_eq!(e.read_u64(args).unwrap(), string);
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}
