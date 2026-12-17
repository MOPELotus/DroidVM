//! Android 16 `Integer.valueOf`, libcore Integer.java lines 1128–1198.
use crate::java::classes::State;
use crate::{jni, Engine, Error, RegisterARM64};
use std::collections::HashSet;

const INTEGER: &str = "java/lang/Integer";
const CACHE: &str = "java/lang/Integer$IntegerCache";
const SIGNATURE: &str = "(I)Ljava/lang/Integer;";

fn dispatch(e: &mut Engine, slot: u32, owner: u64, id: u64, arg: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, owner)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.uc.reg_write(RegisterARM64::X3, arg)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn lookup(
    e: &mut Engine,
    slot: u32,
    owner: u64,
    name: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    let text = format!("{name}\0{descriptor}\0");
    let start = e.alloc_data(text.len() as u64, 8)?;
    e.write(start, text.as_bytes())?;
    dispatch(e, slot, owner, start, start + name.len() as u64 + 1)
}

fn fixture() -> (Engine, u64, u64, u64) {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(INTEGER).unwrap();
    let make = lookup(&mut e, 113, class, "valueOf", SIGNATURE).unwrap();
    assert_ne!(make, 0);
    assert_eq!(
        lookup(&mut e, 113, class, "valueOf", SIGNATURE).unwrap(),
        make
    );
    let read = lookup(&mut e, 33, class, "intValue", "()I").unwrap();
    assert_ne!(read, 0);
    assert_ne!(make, read);
    assert_eq!(e.java_methods.classes[INTEGER].state, State::Initialized);
    assert_eq!(e.java_methods.classes[CACHE].state, State::Uninitialized);
    (e, class, make, read)
}

#[test]
fn lower_bound_short_circuits_but_upper_bound_reads_cache_high() {
    let (mut e, class, make, read) = fixture();
    let mut seen = HashSet::new();
    for value in [i32::MIN, -129, 128, i32::MAX] {
        let low = u64::from(value as u32);
        for _ in 0..2 {
            let object = dispatch(&mut e, 114, class, make, low).unwrap();
            assert_ne!(object, 0);
            assert!(seen.insert(object), "unexpected identity reuse for {value}");
            assert_eq!(dispatch(&mut e, 49, object, read, 0).unwrap(), low);
            let expected = if value < -128 {
                State::Uninitialized
            } else {
                State::Initialized
            };
            assert_eq!(e.java_methods.classes[CACHE].state, expected);
        }
    }
}

#[test]
fn all_cached_values_round_trip_without_aliasing_other_values_or_constructors() {
    let (mut e, class, make, read) = fixture();
    let ctor = lookup(&mut e, 33, class, "<init>", "(I)V").unwrap();
    let first = dispatch(&mut e, 114, class, make, 0).unwrap();
    assert_eq!(e.java_methods.classes[CACHE].state, State::Initialized);
    let fresh = dispatch(&mut e, 28, class, ctor, 0).unwrap();
    assert_ne!(first, fresh);
    let cursor = e.objects.next;
    let mut identities = HashSet::new();
    for i in -128_i32..=127 {
        let low = u64::from(i as u32);
        let object = dispatch(&mut e, 114, class, make, low).unwrap();
        assert_ne!(object, 0);
        assert!(identities.insert(object));
        assert_eq!(dispatch(&mut e, 49, object, read, 0).unwrap(), low);
        assert_eq!(dispatch(&mut e, 114, class, make, low).unwrap(), object);
    }
    assert_eq!(dispatch(&mut e, 114, class, make, 0).unwrap(), first);
    assert!(!identities.contains(&fresh));
    assert_eq!(e.objects.next, cursor);
}

#[test]
fn static_direct_va_list_and_jvalue_share_the_same_cache_and_ignore_upper_bits() {
    let (mut e, class, make, read) = fixture();
    let args = e.alloc_data(8, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    let original = e.read(list, 32).unwrap();
    for value in [-128_i32, -1, 0, 127, 128, -129] {
        let low = u64::from(value as u32);
        let arg = 0x5a5a_5a5a_0000_0000 | low;
        e.write_u64(args, arg).unwrap();
        let mut identities = HashSet::new();
        for (slot, input) in [(115, list), (116, args), (114, arg)] {
            let object = dispatch(&mut e, slot, class, make, input).unwrap();
            identities.insert(object);
            assert_eq!(dispatch(&mut e, 49, object, read, 0).unwrap(), low);
            assert_eq!(e.read(list, 32).unwrap(), original);
            assert_eq!(e.read_u64(args).unwrap(), arg);
        }
        let expected = if (-128..=127).contains(&value) { 1 } else { 3 };
        assert_eq!(identities.len(), expected, "value {value}");
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn invalid_method_lookups_and_invocations_do_not_initialize_cache() {
    let (mut e, class, make, read) = fixture();
    let other = e.intern_class("java/lang/Number").unwrap();
    let count = e.java_methods.ids.len();
    for (slot, owner, descriptor) in [
        (33, class, SIGNATURE),
        (113, other, SIGNATURE),
        (113, class, "(J)Ljava/lang/Integer;"),
        (113, class, "(I)Ljava/lang/Number;"),
        (113, class, "()I"),
    ] {
        assert!(lookup(&mut e, slot, owner, "valueOf", descriptor).is_err());
    }
    assert_eq!(e.java_methods.ids.len(), count);
    let cursor = e.objects.next;
    for (slot, owner, id) in [
        (114, class, 0),
        (114, other, make),
        (114, 0, make),
        (114, class, read),
        (129, class, make),
        (34, class, make),
        (115, class, make),
        (116, class, make),
    ] {
        assert!(dispatch(&mut e, slot, owner, id, 0).is_err());
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.java_methods.classes[CACHE].state, State::Uninitialized);
    assert!(jni::pending(&e).is_none());
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn boolean_singletons_and_new_objects_share_only_their_primitive_value() {
    use crate::java::{boxed::BOOLEAN, types, values::Value};
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(BOOLEAN).unwrap();
    let primitive = types::resolve(&mut e, BOOLEAN, "Z").unwrap();
    let wrap = lookup(&mut e, 113, class, "valueOf", "(Z)Ljava/lang/Boolean;").unwrap();
    let ctor = lookup(&mut e, 33, class, "<init>", "(Z)V").unwrap();
    let read = lookup(&mut e, 33, class, "booleanValue", "()Z").unwrap();
    assert_eq!(
        e.java_methods.classes[BOOLEAN].fields[&("TYPE".into(), "Ljava/lang/Class;".into())],
        Value::Reference(primitive)
    );
    let mut ids = HashSet::new();
    for (word, name) in [(0, "FALSE"), (1, "TRUE")] {
        let canonical = dispatch(&mut e, 114, class, wrap, word).unwrap();
        assert_ne!(canonical, 0);
        assert!(ids.insert(canonical));
        assert_eq!(
            e.java_methods.classes[BOOLEAN].fields[&(name.into(), "Ljava/lang/Boolean;".into())],
            Value::Reference(canonical)
        );
        assert_eq!(dispatch(&mut e, 114, class, wrap, word).unwrap(), canonical);
        assert_eq!(dispatch(&mut e, 37, canonical, read, 0).unwrap(), word);
        for _ in 0..2 {
            let fresh = dispatch(&mut e, 28, class, ctor, word).unwrap();
            assert!(ids.insert(fresh));
            assert_eq!(dispatch(&mut e, 37, fresh, read, 0).unwrap(), word);
        }
    }
    assert!(jni::pending(&e).is_none());
}

#[test]
fn parse_int_accepts_signed_boundaries_and_bmp_digits_without_boxing() {
    let (mut e, class, _, _) = fixture();
    let decimal = lookup(&mut e, 113, class, "parseInt", "(Ljava/lang/String;)I").unwrap();
    let explicit = lookup(&mut e, 113, class, "parseInt", "(Ljava/lang/String;I)I").unwrap();
    for (text, radix, expected) in [
        ("-2147483648", 10, i32::MIN),
        ("+2147483647", 10, i32::MAX),
        ("०٢３", 10, 23),
        ("-0", 10, 0),
        ("-80000000", 16, i32::MIN),
        ("+7fＦＦＦＦｆf", 16, i32::MAX),
        ("-101", 2, -5),
        ("Zｚ", 36, 1295),
    ] {
        let input = e.new_string(text).unwrap();
        e.uc.reg_write(RegisterARM64::X4, radix).unwrap();
        let method = if radix == 10 { decimal } else { explicit };
        let result = dispatch(&mut e, 129, class, method, input).unwrap();
        assert_eq!(jni::pending(&e), None, "{text}");
        assert_eq!(result, u64::from(expected as u32), "{text}");
    }
    assert_eq!(e.java_methods.classes[CACHE].state, State::Uninitialized);
}

#[test]
fn parse_int_raises_android_number_format_with_exact_input_units() {
    use crate::java::constructors::throwable;
    let (mut e, class, _, _) = fixture();
    let explicit = lookup(&mut e, 113, class, "parseInt", "(Ljava/lang/String;I)I").unwrap();
    let mut check = |text: Option<&[u16]>, radix: i32, expected: &[u16]| {
        let input = text.map_or(0, |s| e.new_utf16_string(s).unwrap());
        e.uc.reg_write(RegisterARM64::X4, u64::from(radix as u32))
            .unwrap();
        assert_eq!(dispatch(&mut e, 129, class, explicit, input).unwrap(), 0);
        let object = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::NUMBER_FORMAT
        );
        jni::call(&mut e, 17).unwrap();
        let message = throwable::message(&mut e, object).unwrap();
        assert_eq!(&*crate::strings::contents(&e, message).unwrap(), expected);
    };
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    check(None, 1, &units("s == null"));
    check(
        Some(&[]),
        -1,
        &units("radix -1 less than Character.MIN_RADIX"),
    );
    check(
        Some(&[]),
        37,
        &units("radix 37 greater than Character.MAX_RADIX"),
    );
    for text in [
        "",
        "-",
        "+",
        " 1",
        "1 ",
        "1_2",
        "2147483648",
        "-2147483649",
        "²",
        "Ⅲ",
        "𝟙",
        "−2",
    ] {
        check(
            Some(&units(text)),
            10,
            &units(&format!("For input string: \"{text}\"")),
        );
    }
    for text in ["0xff", "g", "80000000", "-80000001"] {
        check(
            Some(&units(text)),
            16,
            &units(&format!("For input string: \"{text}\" under radix 16")),
        );
    }
    let mut expected = units("For input string: \"");
    expected.extend([0xd800, 0, 0x22]);
    check(Some(&[0xd800, 0]), 10, &expected);
}
