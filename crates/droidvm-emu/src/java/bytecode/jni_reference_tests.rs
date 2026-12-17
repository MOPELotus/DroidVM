//! JNI argument decoding resolves handles only in reference positions.
use super::{
    jni_arguments, Register,
    Register::{Reference, Word},
};
use crate::java::{arrays, Descriptor};
use crate::{jni, Engine, Error, RegisterARM64};

fn attached() -> Engine {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    jni::install_env(&mut e).unwrap();
    e
}

fn reference_slot(e: &mut Engine, slot: u32, object: u64) -> u64 {
    let (env, _) = jni::install_env(e).unwrap();
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    jni::validate_env(e).unwrap();
    jni::call(e, slot).unwrap();
    e.reg(0).unwrap()
}

fn decode(e: &mut Engine, variant: u32, x3: u64, signature: &str) -> Result<Vec<Register>, Error> {
    e.uc.reg_write(RegisterARM64::X3, x3)?;
    jni_arguments(e, variant, &Descriptor::parse(signature)?.parameters)
}

#[test]
fn direct_resolves_global_and_local_handles_but_keeps_identical_wide_bits() {
    let mut e = attached();
    let text = e.new_string("direct").unwrap();
    let array = arrays::allocate(&mut e, "Caller", "[B", 2).unwrap();
    let global = reference_slot(&mut e, 21, text);
    let local = reference_slot(&mut e, 25, array);
    assert!(![0, text].contains(&global));
    assert!(![0, array, global].contains(&local));
    e.uc.reg_write(RegisterARM64::X4, global).unwrap();
    e.uc.reg_write(RegisterARM64::D0, local).unwrap();
    e.uc.reg_write(RegisterARM64::X5, local).unwrap();
    e.uc.reg_write(RegisterARM64::X6, 0).unwrap();
    assert_eq!(
        decode(
            &mut e,
            0,
            global,
            "(Ljava/lang/String;JD[BLjava/lang/Object;)V"
        )
        .unwrap(),
        [
            Reference(text),
            Word(global as u32),
            Word((global >> 32) as u32),
            Word(local as u32),
            Word((local >> 32) as u32),
            Reference(array),
            Reference(0),
        ]
    );
}

#[test]
fn va_list_resolves_gp_and_spilled_references_without_rewriting_the_caller() {
    let mut e = attached();
    let text = e.new_string("saved").unwrap();
    let array = arrays::allocate(&mut e, "Caller", "[[I", 1).unwrap();
    let local = reference_slot(&mut e, 25, text);
    let global = reference_slot(&mut e, 21, array);
    let saved = e.alloc_data(16, 16).unwrap();
    e.write_u64(saved, local).unwrap();
    e.write_u64(saved + 8, global).unwrap();
    let stack = e.alloc_data(8, 16).unwrap();
    e.write_u64(stack, global).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, stack).unwrap();
    e.write_u64(list + 8, saved + 16).unwrap();
    e.write_u32(list + 24, (-16_i32) as u32).unwrap();
    let original = e.read(list, 32).unwrap();
    assert_eq!(
        decode(&mut e, 1, list, "(Ljava/lang/String;J[[I)V").unwrap(),
        [
            Reference(text),
            Word(global as u32),
            Word((global >> 32) as u32),
            Reference(array)
        ]
    );
    assert_eq!(e.read(list, 32).unwrap(), original);
    assert_eq!(e.read_u64(saved).unwrap(), local);
    assert_eq!(e.read_u64(stack).unwrap(), global);
}

#[test]
fn jvalue_resolves_array_and_object_aliases_without_touching_double_bits() {
    let mut e = attached();
    let text = e.new_string("union").unwrap();
    let array = arrays::allocate(&mut e, "Caller", "[Ljava/lang/String;", 1).unwrap();
    let global = reference_slot(&mut e, 21, text);
    let local = reference_slot(&mut e, 25, array);
    let args = e.alloc_data(24, 8).unwrap();
    e.write_u64(args, local).unwrap();
    e.write_u64(args + 8, global).unwrap();
    e.write_u64(args + 16, global).unwrap();
    let original = e.read(args, 24).unwrap();
    assert_eq!(
        decode(&mut e, 2, args, "([Ljava/lang/String;DLjava/lang/String;)V").unwrap(),
        [
            Reference(array),
            Word(global as u32),
            Word((global >> 32) as u32),
            Reference(text)
        ]
    );
    assert_eq!(e.read(args, 24).unwrap(), original);
}

#[test]
fn deleted_handles_fail_in_every_reference_abi_but_remain_valid_long_bits() {
    let mut e = attached();
    let text = e.new_string("alive").unwrap();
    let global = reference_slot(&mut e, 21, text);
    let local = reference_slot(&mut e, 25, global);
    assert_ne!(global, local);
    let args = e.alloc_data(8, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    for (slot, handle) in [(22, global), (23, local)] {
        assert_eq!(
            decode(&mut e, 0, handle, "(Ljava/lang/Object;)V").unwrap(),
            [Reference(text)]
        );
        reference_slot(&mut e, slot, handle);
        e.write_u64(args, handle).unwrap();
        for (variant, input) in [(0, handle), (1, list), (2, args)] {
            assert!(decode(&mut e, variant, input, "(Ljava/lang/Object;)V").is_err());
            assert!(decode(&mut e, variant, input, "([B)V").is_err());
            assert_eq!(
                decode(&mut e, variant, input, "(J)V").unwrap(),
                [Word(handle as u32), Word((handle >> 32) as u32)]
            );
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
    assert_eq!(jni::pending(&e), None);
}
