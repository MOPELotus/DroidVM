//! Android 16 `Integer.java`, lines 1221–1299 and 1325–1339.
use crate::java::{instances, values::Value};
use crate::{jni, Engine, Error, RegisterARM64};
use std::collections::HashSet;

const INTEGER: &str = "java/lang/Integer";

fn dispatch(e: &mut Engine, slot: u32, receiver: u64, id: u64, arg: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, receiver)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.uc.reg_write(RegisterARM64::X3, arg)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn method(e: &mut Engine, name: &str, descriptor: &str) -> u64 {
    let class = e.intern_class(INTEGER).unwrap();
    let text = format!("{name}\0{descriptor}\0");
    let start = e.alloc_data(text.len() as u64, 8).unwrap();
    e.write(start, text.as_bytes()).unwrap();
    let signature = start + name.len() as u64 + 1;
    let id = dispatch(e, 33, class, start, signature).unwrap();
    assert_ne!(id, 0);
    assert_eq!(dispatch(e, 33, class, start, signature).unwrap(), id);
    assert!(dispatch(e, 113, class, start, signature).is_err());
    assert!(jni::pending(e).is_none());
    id
}

#[test]
fn new_integer_all_abis_truncate_jint_and_allocate_fresh_objects() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(INTEGER).unwrap();
    let ctor = method(&mut e, "<init>", "(I)V");
    let read = method(&mut e, "intValue", "()I");
    let hash = method(&mut e, "hashCode", "()I");
    assert_ne!(read, hash);
    let mut objects = HashSet::new();
    let saved = e.alloc_data(16, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list + 8, saved + 16).unwrap();
    e.write_u32(list + 24, (-8_i32) as u32).unwrap();
    let original = e.read(list, 32).unwrap();
    for value in [i32::MIN, -1, 0, 42, i32::MAX] {
        let low = u64::from(value as u32);
        let arg = 0xa5a5_a5a5_0000_0000 | low;
        e.write_u64(saved + 8, arg).unwrap();
        for (slot, input) in [(28, arg), (29, list), (30, saved + 8)] {
            let object = dispatch(&mut e, slot, class, ctor, input).unwrap();
            assert_ne!(object, 0);
            assert!(objects.insert(object));
            assert_eq!(e.read(list, 32).unwrap(), original);
            assert_eq!(e.read_u64(saved + 8).unwrap(), arg);
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.construction, instances::Construction::Complete);
            assert_eq!(
                instance.fields[&(INTEGER.into(), "value".into(), "I".into())],
                Value::Int(value)
            );
            assert_eq!(dispatch(&mut e, 31, object, 0, 0).unwrap(), class);
            for call in 49..=51 {
                assert_eq!(dispatch(&mut e, call, object, read, 0).unwrap(), low);
                assert_eq!(dispatch(&mut e, call, object, hash, 0).unwrap(), low);
            }
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn narrower_results_sign_extend_to_w0_and_long_widens_to_x0() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(INTEGER).unwrap();
    let ctor = method(&mut e, "<init>", "(I)V");
    let byte = method(&mut e, "byteValue", "()B");
    let short = method(&mut e, "shortValue", "()S");
    let long = method(&mut e, "longValue", "()J");
    for (word, narrow, half, wide) in [
        (0x0000_0080, 0xffff_ff80, 0x80, 0x80),
        (0x0000_8001, 1, 0xffff_8001, 0x8001),
        (0xffff_7fff, 0xffff_ffff, 0x7fff, 0xffff_ffff_ffff_7fff),
        (0x8000_0000, 0, 0, 0xffff_ffff_8000_0000),
    ] {
        let object = dispatch(&mut e, 28, class, ctor, word).unwrap();
        for (base, id, expected) in [(40, byte, narrow), (46, short, half), (52, long, wide)] {
            for slot in base..base + 3 {
                assert_eq!(dispatch(&mut e, slot, object, id, 0).unwrap(), expected);
            }
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn float_rounds_ties_to_even_and_double_preserves_all_integer_bits() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(INTEGER).unwrap();
    let ctor = method(&mut e, "<init>", "(I)V");
    let float = method(&mut e, "floatValue", "()F");
    let double = method(&mut e, "doubleValue", "()D");
    // Halfway cases just past 2^24 must choose the even significand.
    for (value, rounded_bits) in [
        (16_777_217, 0x4b80_0000_u32),
        (16_777_219, 0x4b80_0002),
        (-16_777_217, 0xcb80_0000),
        (i32::MAX, 0x4f00_0000),
        (i32::MIN, 0xcf00_0000),
    ] {
        let object = dispatch(&mut e, 28, class, ctor, u64::from(value as u32)).unwrap();
        for (base, id, reg, bits) in [
            (55, float, RegisterARM64::S0, u64::from(rounded_bits)),
            (58, double, RegisterARM64::D0, f64::from(value).to_bits()),
        ] {
            for slot in base..base + 3 {
                e.uc.reg_write(reg, 0).unwrap();
                dispatch(&mut e, slot, object, id, 0).unwrap();
                assert_eq!(
                    e.uc.reg_read(reg).unwrap(),
                    bits,
                    "slot {slot}, int {value}"
                );
            }
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn invalid_receivers_method_kinds_and_result_families_do_not_publish_values() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(INTEGER).unwrap();
    let ctor = method(&mut e, "<init>", "(I)V");
    let read = method(&mut e, "intValue", "()I");
    let other = e.intern_class("java/lang/String").unwrap();
    let wrong = e.new_string("42").unwrap();
    let uninitialized = instances::allocate(&mut e, INTEGER, "Ljava/lang/Integer;").unwrap();
    let object = dispatch(&mut e, 28, class, ctor, 42).unwrap();
    let cursor = e.objects.next;
    for receiver in [0, class, wrong, uninitialized, u64::MAX] {
        for slot in 49..=51 {
            assert!(dispatch(&mut e, slot, receiver, read, 0).is_err());
        }
    }
    for (slot, receiver, id) in [
        (28, other, ctor),
        (28, class, read),
        (49, object, ctor),
        (49, object, 0),
        (52, object, read),
        (129, class, read),
    ] {
        assert!(dispatch(&mut e, slot, receiver, id, 0).is_err());
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(dispatch(&mut e, 49, object, read, 0).unwrap(), 42);
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn long_value_preserves_signed_bits_across_all_virtual_families() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(crate::java::boxed::LONG).unwrap();
    let id = super::super::file_jni_tests::method(&mut e, class, "longValue", "()J");
    let value = i64::MIN + 0x1234_5678;
    let receiver = crate::java::boxed::new_long(&mut e, value).unwrap();
    for slot in 52..=54 {
        assert_eq!(
            dispatch(&mut e, slot, receiver, id, 0).unwrap(),
            value as u64
        );
    }
}

#[test]
fn integer_erased_comparable_bridge_resolves_and_compares_instances() {
    use crate::java::{boxed, linking::Dispatch};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let target = MemberReference {
        owner: "Ljava/lang/Comparable;".into(),
        name: "compareTo".into(),
        descriptor: "(Ljava/lang/Object;)I".into(),
    };
    assert!(boxed::declared(
        &e,
        "java/lang/Comparable",
        "compareTo",
        "(Ljava/lang/Object;)I",
        false
    )
    .unwrap());
    assert!(boxed::declared(
        &e,
        INTEGER,
        "compareTo",
        "(Ljava/lang/Object;)I",
        false
    )
    .unwrap());
    assert!(e.java_methods.classes[INTEGER]
        .definition
        .methods
        .iter()
        .any(|method| {
            method.name == "compareTo"
                && method.descriptor == "(Ljava/lang/Object;)I"
                && method.access_flags == 0x1041
                && method.code.is_none()
        }));

    let left = boxed::new_integer(&mut e, -7).unwrap();
    let right = boxed::new_integer(&mut e, 11).unwrap();
    let (owner, index) = crate::java::linking::virtual_method(
        &mut e,
        "test/Caller",
        &target,
        left,
        Dispatch::Interface,
    )
    .unwrap();
    assert_eq!(owner, INTEGER);
    assert_eq!(
        e.java_methods.classes[&owner].definition.methods[index].descriptor,
        "(Ljava/lang/Object;)I"
    );
    assert_eq!(
        super::invoke(&mut e, &target, left, &[crate::java::bytecode::Register::Reference(right)])
            .unwrap(),
        Some(crate::java::bytecode::Returned::Word((-1_i32) as u32))
    );
    assert_eq!(
        super::super::native_virtual::modeled_bootstrap_interface(
            &mut e,
            "test/Caller",
            &target,
            left,
            &[crate::java::bytecode::Register::Reference(right)],
        )
        .unwrap(),
        Some(crate::java::bytecode::Returned::Word((-1_i32) as u32))
    );
}

#[test]
fn number_owner_dispatches_to_integer_long_and_double_conversions() {
    use crate::java::{boxed, bytecode::Returned};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    for (name, descriptor) in [
        ("byteValue", "()B"),
        ("shortValue", "()S"),
        ("intValue", "()I"),
        ("longValue", "()J"),
        ("floatValue", "()F"),
        ("doubleValue", "()D"),
    ] {
        assert!(crate::java::boxed::declared(
            &e,
            "java/lang/Number",
            name,
            descriptor,
            false
        )
        .unwrap());
    }
    let integer = boxed::new_integer(&mut e, -129).unwrap();
    let long = boxed::new_long(&mut e, 16_777_217).unwrap();
    let double_bits = (-129.75_f64).to_bits();
    let double = boxed::double_value_of(&mut e, double_bits).unwrap();

    let target = |name: &str, descriptor: &str| MemberReference {
        owner: "Ljava/lang/Number;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    for (receiver, name, descriptor, expected) in [
        (
            integer,
            "byteValue",
            "()B",
            Returned::Word(i32::from(-129_i32 as i8) as u32),
        ),
        (
            integer,
            "longValue",
            "()J",
            Returned::Wide((-129_i64) as u64),
        ),
        (long, "intValue", "()I", Returned::Word(16_777_217)),
        (
            long,
            "doubleValue",
            "()D",
            Returned::Wide((16_777_217_f64).to_bits()),
        ),
        (double, "intValue", "()I", Returned::Word((-129_i32) as u32)),
        (double, "doubleValue", "()D", Returned::Wide(double_bits)),
    ] {
        assert_eq!(
            super::boxed_method(&mut e, &target(name, descriptor), receiver, &[]).unwrap(),
            Some(expected),
            "{name}{descriptor} on {receiver:#x}"
        );
    }
}
