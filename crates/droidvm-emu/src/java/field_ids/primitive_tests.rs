//! ARM64 JNI primitive fields share the declared DEX storage.
use super::tests::{field, install, query};
use crate::java::{
    fields::{self, Operand},
    instances::{self, Construction},
};
use crate::{jni, Engine, RegisterARM64};
use droidvm_apk::dex::{InitialValue, MemberReference};

const OWNER: &str = "test/PrimitiveFields";

fn object(e: &mut Engine) -> u64 {
    let id = instances::allocate(e, OWNER, "Ltest/PrimitiveFields;").unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}

fn get(e: &mut Engine, slot: u32, receiver: u64, id: u64, ty: &str) -> u64 {
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    e.uc.reg_write(RegisterARM64::D0, u64::MAX).unwrap();
    e.set_ret(u64::MAX).unwrap();
    jni::call(e, slot).unwrap();
    let result = match ty {
        "F" => RegisterARM64::S0,
        "D" => RegisterARM64::D0,
        _ => RegisterARM64::X0,
    };
    e.uc.reg_read(result).unwrap()
}

fn set(e: &mut Engine, slot: u32, receiver: u64, id: u64, ty: &str, bits: u64) {
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    // Field setters have a fixed prototype. The first FP parameter is
    // neither a promoted vararg nor a value from X3.
    e.uc.reg_write(RegisterARM64::X3, 0x1111_2222_3333_4444)
        .unwrap();
    e.uc.reg_write(RegisterARM64::D0, 0x5555_6666_7777_8888)
        .unwrap();
    let input = match ty {
        "F" => RegisterARM64::S0,
        "D" => RegisterARM64::D0,
        _ => RegisterARM64::X3,
    };
    e.uc.reg_write(input, bits).unwrap();
    jni::call(e, slot).unwrap();
}

fn operand(kind: u8, bits: u64) -> Operand {
    if kind == 1 {
        Operand::Wide(bits)
    } else {
        Operand::Word(bits as u32)
    }
}

fn exercise(is_static: bool, volatile: bool) {
    use InitialValue::{Boolean, Byte, Char, DoubleBits, FloatBits, Int, Long, Short};
    let mut e = Engine::new().unwrap();
    // Descriptor, instance getter, DEX field opcode kind, seed, setter bits,
    // getter result. Garbage above narrow arguments must not reach storage.
    let cases = [
        ("Z", 96, 3, Boolean(false), 0xfeed_beef_0000_0101, 1),
        ("B", 97, 4, Byte(0), 0xfeed_beef_0000_0080, 0xffff_ff80),
        ("C", 98, 5, Char(0), 0xfeed_beef_ffff_ff81, 0xff81),
        ("S", 99, 6, Short(0), 0xfeed_beef_0000_8001, 0xffff_8001),
        ("I", 100, 0, Int(0), 0xfeed_beef_8000_0001, 0x8000_0001),
        (
            "J",
            101,
            1,
            Long(0),
            0x8000_dead_beef_1234,
            0x8000_dead_beef_1234,
        ),
        ("F", 102, 0, FloatBits(0), 0x7fc0_4321, 0x7fc0_4321),
        (
            "D",
            103,
            1,
            DoubleBits(0),
            0xfff8_dead_beef_cafe,
            0xfff8_dead_beef_cafe,
        ),
    ];
    let declarations = cases
        .iter()
        .map(|(ty, _, _, seed, _, _)| {
            let flags = if is_static { 9 } else { 1 };
            let mut declaration = field(ty, ty, if volatile { flags | 0x40 } else { flags });
            if is_static {
                declaration.initial_value = Some(seed.clone());
            }
            declaration
        })
        .collect();
    install(&mut e, OWNER, "java/lang/Object", &[], 1, declarations);
    let class = e.intern_class(OWNER).unwrap();
    let receiver = if is_static { class } else { object(&mut e) };
    let sibling = (!is_static).then(|| object(&mut e));
    for (ty, instance_getter, kind, _, raw, expected) in cases {
        let id = query(&mut e, OWNER, ty, ty, is_static).unwrap();
        let getter = instance_getter + if is_static { 50 } else { 0 };
        let target = MemberReference {
            owner: format!("L{OWNER};"),
            name: ty.into(),
            descriptor: ty.into(),
        };
        assert_eq!(get(&mut e, getter, receiver, id, ty), 0, "{ty}");
        set(&mut e, getter + 9, receiver, id, ty, raw);
        assert_eq!(get(&mut e, getter, receiver, id, ty), expected, "{ty}");
        if let Some(other) = sibling {
            assert_eq!(get(&mut e, getter, other, id, ty), 0, "{ty}");
        }
        let seen = if is_static {
            fields::read(&mut e, OWNER, &target, kind)
        } else {
            fields::read_instance(&mut e, OWNER, &target, kind, receiver)
        };
        assert_eq!(seen.unwrap(), operand(kind, expected), "{ty}");
        let reset = operand(kind, 0);
        if is_static {
            fields::write(&mut e, OWNER, "reset", &target, kind, reset).unwrap();
        } else {
            fields::write_instance(&mut e, OWNER, "reset", &target, kind, receiver, reset).unwrap();
        }
        assert_eq!(get(&mut e, getter, receiver, id, ty), 0, "{ty}");
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
    assert!(jni::pending(&e).is_none());
}

#[test]
fn instance_primitive_abi_preserves_widths_and_isolates_receivers() {
    exercise(false, false);
}

#[test]
fn static_primitive_abi_preserves_widths_and_shares_dex_storage() {
    exercise(true, false);
}

#[test]
fn volatile_primitive_access_shares_all_eight_typed_slots_with_dex() {
    exercise(false, true);
    exercise(true, true);
}

#[test]
fn wrong_kinds_final_volatile_and_pending_exceptions_leave_fields_intact() {
    use crate::java::constructors::throwable;
    let mut e = Engine::new().unwrap();
    install(
        &mut e,
        OWNER,
        "java/lang/Object",
        &[],
        1,
        vec![
            field("plain", "I", 9),
            field("invalidStatic", "I", 0x59),
            field("invalidMember", "I", 0x51),
            field("boolean", "Z", 1),
        ],
    );
    let class = e.intern_class(OWNER).unwrap();
    let receiver = object(&mut e);
    let plain = query(&mut e, OWNER, "plain", "I", true).unwrap();
    let invalid_static = query(&mut e, OWNER, "invalidStatic", "I", true).unwrap();
    let member = query(&mut e, OWNER, "invalidMember", "I", false).unwrap();
    let boolean = query(&mut e, OWNER, "boolean", "Z", false).unwrap();
    for (owner, id, slot) in [
        (class, invalid_static, 150),
        (class, invalid_static, 159),
        (receiver, member, 100),
        (receiver, member, 109),
        (class, plain, 161),
        (class, plain, 152),
        (receiver, boolean, 105),
    ] {
        e.uc.reg_write(RegisterARM64::X1, owner).unwrap();
        e.uc.reg_write(RegisterARM64::X2, id).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 2).unwrap();
        assert!(jni::call(&mut e, slot).is_err());
    }
    assert_eq!(get(&mut e, 96, receiver, boolean, "Z"), 0);
    let exception = throwable::no_such_method(&mut e, "earlier").unwrap();
    jni::raise(&mut e, exception).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, plain).unwrap();
    e.uc.reg_write(RegisterARM64::X3, 11).unwrap();
    assert!(jni::call(&mut e, 159).is_err());
    assert_eq!(jni::pending(&e), Some(exception));
    jni::call(&mut e, 17).unwrap();
    assert_eq!(get(&mut e, 150, class, plain, "I"), 7);
}

#[test]
fn inherited_interface_field_uses_declaring_storage_without_an_extra_clinit() {
    use crate::java::classes::State;
    let mut e = Engine::new().unwrap();
    let interface = "test/Constants";
    install(
        &mut e,
        interface,
        "java/lang/Object",
        &[],
        0x601,
        vec![field("code", "I", 25)],
    );
    install(&mut e, OWNER, "java/lang/Object", &[interface], 1, vec![]);
    let class = e.intern_class(OWNER).unwrap();
    let id = query(&mut e, OWNER, "code", "I", true).unwrap();
    assert_eq!(
        e.java_methods.classes[interface].state,
        State::Uninitialized
    );
    assert_eq!(get(&mut e, 150, class, id, "I"), 0);
    assert_eq!(
        e.java_methods.classes[interface].state,
        State::Uninitialized
    );
    let direct = query(&mut e, interface, "code", "I", true).unwrap();
    assert_eq!(direct, id);
    assert_eq!(get(&mut e, 150, class, id, "I"), 7);
}
