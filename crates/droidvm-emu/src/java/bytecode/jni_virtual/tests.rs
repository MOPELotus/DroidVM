//! Offline virtual dispatch through JNI method lookup and the direct, V and A slots.
use crate::java::arrays;
use crate::{jni, strings, Engine, Error, RegisterARM64};
use std::collections::HashSet;

const STRING: &str = "java/lang/String";
// Includes NUL, a surrogate pair, an unpaired high surrogate, and a high char.
const UNITS: [u16; 6] = [0x0041, 0, 0xd83d, 0xde42, 0xd800, 0xffff];

fn text(e: &mut Engine, value: &str) -> u64 {
    let address = e.alloc_data(value.len() as u64 + 1, 8).unwrap();
    e.write(address, value.as_bytes()).unwrap();
    e.write(address + value.len() as u64, &[0]).unwrap();
    address
}

fn dispatch(e: &mut Engine, slot: u32, receiver: u64, id: u64, arg: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, receiver)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.uc.reg_write(RegisterARM64::X3, arg)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn lookup(e: &mut Engine, class: u64, name: &str, descriptor: &str) -> Result<u64, Error> {
    let method = text(e, name);
    let signature = text(e, descriptor);
    dispatch(e, 33, class, method, signature)
}

fn method(e: &mut Engine, name: &str, descriptor: &str) -> u64 {
    let class = e.intern_class(STRING).unwrap();
    let id = lookup(e, class, name, descriptor).unwrap();
    assert_ne!(id, 0);
    assert_eq!(lookup(e, class, name, descriptor).unwrap(), id);
    id
}

// One GP argument fits directly in x3, in the last saved GP slot of a
// va_list, or in one jvalue union. The caller retains both memory layouts.
fn argument_forms(e: &mut Engine, arg: u64) -> [u64; 3] {
    let saved = e.alloc_data(16, 16).unwrap();
    e.write_u64(saved + 8, arg).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list + 8, saved + 16).unwrap();
    e.write_u32(list + 24, (-8_i32) as u32).unwrap();
    [arg, list, saved + 8]
}

fn with_argument(
    e: &mut Engine,
    base: u32,
    receiver: u64,
    id: u64,
    arg: u64,
    expected: Option<u64>,
) {
    let [direct, list, array] = argument_forms(e, arg);
    let original = e.read(list, 32).unwrap();
    for (slot, value) in [(base, direct), (base + 1, list), (base + 2, array)] {
        let result = dispatch(e, slot, receiver, id, value);
        match expected {
            Some(raw) => assert_eq!(result.unwrap(), raw, "JNI slot {slot}"),
            None => assert!(result.is_err(), "JNI slot {slot} accepted bad argument"),
        }
        assert_eq!(e.read(list, 32).unwrap(), original);
        assert_eq!(e.read_u64(array).unwrap(), arg);
    }
}

#[test]
fn time_unit_conversions_accept_long_arguments_through_jni() {
    use crate::java::{bootstrap::time_unit::UNIT, values::Value};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(UNIT).unwrap();
    for (name, expected) in [
        ("toNanos", -86_401_123_000_000_i64),
        ("toMicros", -86_401_123_000),
        ("toMillis", -86_401_123),
        ("toSeconds", -86_401),
        ("toMinutes", -1440),
        ("toHours", -24),
        ("toDays", -1),
    ] {
        let method = lookup(&mut e, class, name, "(J)J").unwrap();
        let Value::Reference(ms) =
            e.java_methods.classes[UNIT].fields[&("MILLISECONDS".into(), format!("L{UNIT};"))]
        else {
            panic!()
        };
        with_argument(
            &mut e,
            52,
            ms,
            method,
            (-86_401_123_i64) as u64,
            Some(expected as u64),
        );
    }
    assert!(lookup(&mut e, class, "toNanos", "(I)J").is_err());
}

fn atomic_accessors(owner: &str, ty: &str, get_slot: u32, initial: i32, updates: [i32; 3]) {
    use crate::java::values::Value;

    let mut e = Engine::new().unwrap();
    let class = e.intern_class(owner).unwrap();
    let setter = format!("({ty})V");
    let init = lookup(&mut e, class, "<init>", &setter).unwrap();
    let get = lookup(&mut e, class, "get", &format!("(){ty}")).unwrap();
    let set = lookup(&mut e, class, "set", &setter).unwrap();
    assert!(init != 0 && get != 0 && set != 0);
    let object = dispatch(&mut e, 28, class, init, u64::from(initial as u32)).unwrap();
    assert_ne!(object, 0);
    // Both classes use a volatile int, including the boolean specialization.
    let key = (owner.into(), "value".into(), "I".into());
    let check = |e: &mut Engine, expected: i32| {
        assert_eq!(
            e.java_instances.values[&object].fields[&key],
            Value::Int(expected)
        );
        for slot in get_slot..=get_slot + 2 {
            let result = dispatch(e, slot, object, get, 0).unwrap();
            assert_eq!(result as u32, expected as u32, "{owner} JNI slot {slot}");
        }
        assert_eq!(jni::pending(e), None);
    };
    check(&mut e, initial);
    for (variant, value) in updates.into_iter().enumerate() {
        let arg = argument_forms(&mut e, u64::from(value as u32))[variant];
        dispatch(&mut e, 61 + variant as u32, object, set, arg).unwrap();
        check(&mut e, value);
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn atomic_boolean_get_and_set_share_the_integer_value_field() {
    atomic_accessors(
        "java/util/concurrent/atomic/AtomicBoolean",
        "Z",
        37,
        1,
        [0, 1, 0],
    );
}

#[test]
fn atomic_boolean_exchange_returns_the_previous_value_through_all_jni_forms() {
    use crate::java::atomic::BOOLEAN;
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(BOOLEAN).unwrap();
    let init = lookup(&mut e, class, "<init>", "(Z)V").unwrap();
    let exchange = lookup(&mut e, class, "getAndSet", "(Z)Z").unwrap();
    let get = lookup(&mut e, class, "get", "()Z").unwrap();
    let id = dispatch(&mut e, 28, class, init, 0).unwrap();
    assert_ne!(exchange, 0);
    for (variant, (new, old)) in [(1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
        let arg = argument_forms(&mut e, new)[variant];
        assert_eq!(
            dispatch(&mut e, 37 + variant as u32, id, exchange, arg).unwrap(),
            old
        );
        assert_eq!(dispatch(&mut e, 37, id, get, 0).unwrap(), new);
    }
    assert!(jni::pending(&e).is_none());
}

#[test]
fn atomic_integer_get_and_set_preserve_signed_jint_bits() {
    atomic_accessors(
        "java/util/concurrent/atomic/AtomicInteger",
        "I",
        49,
        -17,
        [i32::MIN, 0, i32::MAX],
    );
}

#[test]
fn int_methods_count_utf16_units_and_return_wrapped_java_hashes() {
    let mut e = Engine::new().unwrap();
    let hash = method(&mut e, "hashCode", "()I");
    let length = method(&mut e, "length", "()I");
    assert_ne!(hash, length);
    let sample = e.new_utf16_string(&UNITS).unwrap();
    let empty = e.new_string("").unwrap();
    let ascii = e.new_string("abc").unwrap();
    for slot in 49..=51 {
        // No native argument storage is needed for a zero-argument descriptor.
        for (receiver, count, code) in [
            (empty, 0, 0),
            (ascii, 3, 96354),
            (sample, 6, 0xd494_60c3_u32),
        ] {
            assert_eq!(dispatch(&mut e, slot, receiver, length, 0).unwrap(), count);
            for _ in 0..2 {
                assert_eq!(
                    dispatch(&mut e, slot, receiver, hash, 0).unwrap() as u32,
                    code
                );
            }
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn pending_exception_blocks_virtual_calls_before_argument_reads_and_allocation() {
    let mut e = Engine::new().unwrap();
    let copy = method(&mut e, "toCharArray", "()[C");
    let char_at = method(&mut e, "charAt", "(I)C");
    let sample = e.new_utf16_string(&UNITS).unwrap();
    let original =
        crate::java::constructors::throwable::no_such_method(&mut e, "original").unwrap();
    jni::raise(&mut e, original).unwrap();
    let next = e.objects.next;
    for (slot, id) in [
        (34, copy),
        (35, copy),
        (36, copy),
        (44, char_at),
        (45, char_at),
    ] {
        // The V and A forms of charAt would read an invalid argument pointer.
        assert!(matches!(
            dispatch(&mut e, slot, sample, id, 0),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(original));
        assert_eq!(e.objects.next, next);
    }
    jni::call(&mut e, 17).unwrap();
    let chars = dispatch(&mut e, 34, sample, copy, 0).unwrap();
    assert_eq!(arrays::descriptor(&e, chars), Some("[C"));
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn throwable_virtual_to_string() {
    use crate::java::constructors::throwable;
    let mut e = Engine::new().unwrap();
    for owner in ["java/lang/Object", "java/lang/Throwable"] {
        let base = e.intern_class(owner).unwrap();
        let id = lookup(&mut e, base, "toString", "()Ljava/lang/String;").unwrap();
        for (obj, expected) in [
            (
                throwable::throw_null(&mut e).unwrap(),
                "java.lang.NullPointerException",
            ),
            (
                throwable::null_with_message(&mut e, "oops").unwrap(),
                "java.lang.NullPointerException: oops",
            ),
            (
                throwable::null_with_message(&mut e, "").unwrap(),
                "java.lang.NullPointerException: ",
            ),
        ] {
            let result = dispatch(&mut e, 34, obj, id, 0).unwrap();
            assert_eq!(
                strings::contents(&e, result).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
        }
    }
    let base = e.intern_class("java/lang/Throwable").unwrap();
    assert!(
        !matches!(lookup(&mut e,base,"getOurStackTrace","()[Ljava/lang/StackTraceElement;"),Ok(id) if id!=0)
    );
}

#[test]
fn throwable_get_message_preserves_the_original_string_or_null_on_illegal_state() {
    let mut e = Engine::new().unwrap();
    let base = e.intern_class("java/lang/Throwable").unwrap();
    let leaf = e.intern_class("java/lang/IllegalStateException").unwrap();
    let get_message = lookup(&mut e, base, "getMessage", "()Ljava/lang/String;").unwrap();
    assert_eq!(
        lookup(&mut e, leaf, "getMessage", "()Ljava/lang/String;").unwrap(),
        get_message
    );
    let init = lookup(&mut e, leaf, "<init>", "(Ljava/lang/String;)V").unwrap();
    assert_ne!(get_message, 0);
    assert_ne!(init, 0);
    let message = e.new_utf16_string(&UNITS).unwrap();
    for expected in [message, 0] {
        let exception = dispatch(&mut e, 28, leaf, init, expected).unwrap();
        assert_ne!(exception, 0);
        for slot in 34..=36 {
            let actual = dispatch(&mut e, slot, exception, get_message, 0).unwrap();
            assert_eq!(actual, expected, "JNI slot {slot}");
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn throwable_localized_message_inherits_the_original_utf16_reference() {
    let mut e = Engine::new().unwrap();
    let base = e.intern_class("java/lang/Throwable").unwrap();
    let leaf = e.intern_class("java/lang/IllegalStateException").unwrap();
    let localized = lookup(&mut e, base, "getLocalizedMessage", "()Ljava/lang/String;").unwrap();
    assert_ne!(localized, 0);
    assert_eq!(
        lookup(&mut e, leaf, "getLocalizedMessage", "()Ljava/lang/String;").unwrap(),
        localized
    );
    let init = lookup(&mut e, leaf, "<init>", "(Ljava/lang/String;)V").unwrap();
    for message in [
        0,
        e.new_string("").unwrap(),
        e.new_utf16_string(&UNITS).unwrap(),
    ] {
        let exception = dispatch(&mut e, 28, leaf, init, message).unwrap();
        assert_ne!(exception, 0);
        for slot in 34..=36 {
            assert_eq!(
                dispatch(&mut e, slot, exception, localized, 0).unwrap(),
                message
            );
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn to_string_returns_the_receiver_and_char_arrays_are_fresh_copies() {
    let mut e = Engine::new().unwrap();
    let identity = method(&mut e, "toString", "()Ljava/lang/String;");
    let copy = method(&mut e, "toCharArray", "()[C");
    let sample = e.new_utf16_string(&UNITS).unwrap();
    let empty = e.new_string("").unwrap();
    let mut arrays_seen = HashSet::new();
    for slot in 34..=36 {
        for receiver in [sample, empty] {
            assert_eq!(
                dispatch(&mut e, slot, receiver, identity, 0).unwrap(),
                receiver
            );
            let chars = dispatch(&mut e, slot, receiver, copy, 0).unwrap();
            assert!(arrays_seen.insert(chars));
            assert_eq!(arrays::descriptor(&e, chars), Some("[C"));
            let expected = strings::contents(&e, receiver).unwrap();
            assert_eq!(arrays::length(&e, chars).unwrap(), expected.len());
            for (index, &unit) in expected.iter().enumerate() {
                assert_eq!(arrays::get_char(&e, chars, index as i32).unwrap(), unit);
            }
            if receiver == sample {
                arrays::set_char(&mut e, chars, 0, 0x42).unwrap();
                assert_eq!(&*strings::contents(&e, sample).unwrap(), &UNITS);
            }
        }
    }
}

#[test]
fn boolean_methods_implement_content_equality_and_accept_non_string_objects() {
    let mut e = Engine::new().unwrap();
    let is_empty = method(&mut e, "isEmpty", "()Z");
    let equals = method(&mut e, "equals", "(Ljava/lang/Object;)Z");
    let sample = e.new_utf16_string(&UNITS).unwrap();
    let same = e.new_utf16_string(&UNITS).unwrap();
    let empty = e.new_string("").unwrap();
    let nul = e.new_utf16_string(&[0]).unwrap();
    let mut changed = UNITS;
    changed[4] = 0xd801;
    let different = e.new_utf16_string(&changed).unwrap();
    let chars = arrays::from_chars(&mut e, STRING, &UNITS).unwrap();
    let mirror = e.intern_class(STRING).unwrap();
    assert_ne!(sample, same);
    for slot in 37..=39 {
        assert_eq!(dispatch(&mut e, slot, empty, is_empty, 0).unwrap(), 1);
        assert_eq!(dispatch(&mut e, slot, nul, is_empty, 0).unwrap(), 0);
    }
    for (object, expected) in [
        (0, 0),
        (sample, 1),
        (same, 1),
        (different, 0),
        (empty, 0),
        (chars, 0),
        (mirror, 0),
    ] {
        with_argument(&mut e, 37, sample, equals, object, Some(expected));
    }
    with_argument(&mut e, 37, sample, equals, u64::MAX, None);
}

#[test]
fn char_at_uses_signed_jint_indices_and_unsigned_utf16_results() {
    let mut e = Engine::new().unwrap();
    let id = method(&mut e, "charAt", "(I)C");
    let sample = e.new_utf16_string(&UNITS).unwrap();
    for (index, &expected) in UNITS.iter().enumerate() {
        let arg = 0xfeed_face_0000_0000 | index as u64;
        with_argument(&mut e, 43, sample, id, arg, Some(u64::from(expected)));
    }
    let empty = e.new_string("").unwrap();
    for (receiver, index) in [
        (sample, UNITS.len() as i32),
        (sample, i32::MAX),
        (sample, -1),
        (empty, 0),
    ] {
        let len = strings::contents(&e, receiver).unwrap().len();
        let expected = format!("length={len}; index={index}");
        let arg = u64::from(index as u32);
        let [direct, list, array] = argument_forms(&mut e, arg);
        let original = e.read(list, 32).unwrap();
        for (slot, value) in [(43, direct), (44, list), (45, array)] {
            assert_eq!(dispatch(&mut e, slot, receiver, id, value).unwrap(), 0);
            let thrown = jni::pending(&e).expect("charAt bounds exception");
            let instance = &e.java_instances.values[&thrown];
            assert_eq!(instance.class, "java/lang/StringIndexOutOfBoundsException");
            let crate::java::values::Value::Reference(message) = instance.fields[&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!("missing exception message")
            };
            assert_eq!(
                String::from_utf16(&strings::contents(&e, message).unwrap()).unwrap(),
                expected
            );
            jni::call(&mut e, 17).unwrap();
            assert_eq!(jni::pending(&e), None);
            assert_eq!(e.read(list, 32).unwrap(), original);
            assert_eq!(e.read_u64(array).unwrap(), arg);
        }
    }
    assert_eq!(&*strings::contents(&e, sample).unwrap(), &UNITS);
}

#[test]
fn rejects_bad_lookup_signatures_receivers_ids_and_wrong_return_families() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let other = e.intern_class("test/Other").unwrap();
    let length = method(&mut e, "length", "()I");
    let chars = method(&mut e, "toCharArray", "()[C");
    let ctor = method(&mut e, "<init>", "()V");
    let count = e.java_methods.ids.len();
    for (owner, name, descriptor) in [
        (other, "length", "()I"),
        (class, "length", "()J"),
        (class, "charAt", "(I)I"),
        (class, "equals", "(Ljava/lang/String;)Z"),
        (class, "unknown", "()I"),
    ] {
        assert!(lookup(&mut e, owner, name, descriptor).is_err());
    }
    assert_eq!(e.java_methods.ids.len(), count);
    let receiver = e.new_string("abc").unwrap();
    let array = arrays::from_chars(&mut e, STRING, &[97]).unwrap();
    let cursor = e.objects.next;
    for variant in 0..3 {
        for (base, object, method_id) in [
            (49, 0, length),
            (49, u64::MAX, length),
            (49, array, length),
            (49, class, length),
            (49, receiver, 0),
            (49, receiver, u64::MAX),
            (34, receiver, ctor),
            (49, receiver, chars),
            (34, receiver, length),
            (37, receiver, length),
            (43, receiver, length),
        ] {
            assert!(dispatch(&mut e, base + variant, object, method_id, 0).is_err());
            assert_eq!(e.objects.next, cursor);
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn nonempty_calls_reject_missing_or_unreadable_argument_storage() {
    let mut e = Engine::new().unwrap();
    let char_at = method(&mut e, "charAt", "(I)C");
    let equals = method(&mut e, "equals", "(Ljava/lang/Object;)Z");
    let sample = e.new_string("abc").unwrap();
    for (slot, id) in [(44, char_at), (45, char_at), (38, equals), (39, equals)] {
        for pointer in [0, u64::MAX] {
            assert!(dispatch(&mut e, slot, sample, id, pointer).is_err());
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

fn boolean_arguments(e: &mut Engine, receiver: u64, id: u64, args: &[u64], expected: Option<bool>) {
    assert!((2..=4).contains(&args.len()));
    let size = args.len() as u64 * 8;
    let saved = e.alloc_data(size, 16).unwrap();
    for (index, &arg) in args.iter().enumerate() {
        e.write_u64(saved + index as u64 * 8, arg).unwrap();
    }
    for (&arg, reg) in
        args[1..]
            .iter()
            .zip([RegisterARM64::X4, RegisterARM64::X5, RegisterARM64::X6])
    {
        e.uc.reg_write(reg, arg).unwrap();
    }
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list + 8, saved + size).unwrap();
    e.write_u32(list + 24, (-(size as i32)) as u32).unwrap();
    let before = e.read(list, 32).unwrap();
    for (slot, arg) in [(37, args[0]), (38, list), (39, saved)] {
        let result = dispatch(e, slot, receiver, id, arg);
        match expected {
            Some(value) => assert_eq!(result.unwrap(), u64::from(value), "slot {slot}"),
            None => assert!(result.is_err(), "slot {slot} accepted invalid argument"),
        }
        assert_eq!(e.read(list, 32).unwrap(), before);
    }
}

#[test]
fn prefix_and_suffix_use_exact_utf16_slices_in_all_three_jni_forms() {
    let mut e = Engine::new().unwrap();
    let prefix = method(&mut e, "startsWith", "(Ljava/lang/String;)Z");
    let at = method(&mut e, "startsWith", "(Ljava/lang/String;I)Z");
    let suffix = method(&mut e, "endsWith", "(Ljava/lang/String;)Z");
    assert_ne!(prefix, at);
    let string = e.new_utf16_string(&[0, 0xd83e, 0xdd80, 97]).unwrap();
    let left = e.new_utf16_string(&[0, 0xd83e]).unwrap();
    let right = e.new_utf16_string(&[0xdd80, 97]).unwrap();
    let empty = e.new_string("").unwrap();
    for (arg, starts, ends) in [(left, 1, 0), (right, 0, 1), (empty, 1, 1), (string, 1, 1)] {
        with_argument(&mut e, 37, string, prefix, arg, Some(starts));
        with_argument(&mut e, 37, string, suffix, arg, Some(ends));
    }
    for (arg, offset, result) in [
        (right, 0xaaaa_bbbb_0000_0002, true),
        (right, 3, false),
        (empty, 4, true),
        (empty, 5, false),
        (empty, u64::from(u32::MAX), false),
        (empty, i32::MAX as u64, false),
    ] {
        boolean_arguments(&mut e, string, at, &[arg, offset], Some(result));
    }
    let wrong = e.intern_class(STRING).unwrap();
    for arg in [0, wrong] {
        with_argument(&mut e, 37, string, suffix, arg, None);
        boolean_arguments(&mut e, string, at, &[arg, u64::MAX], None);
    }
}

#[test]
fn region_matches_widens_signed_bounds_before_comparing_code_units() {
    let mut e = Engine::new().unwrap();
    let id = method(&mut e, "regionMatches", "(ILjava/lang/String;II)Z");
    let a = e.new_string("A🦀b").unwrap();
    let b = e.new_utf16_string(&[0xdd80, 98, 0]).unwrap();
    let max = i32::MAX as u64;
    let negative = u64::from(u32::MAX);
    for (args, expected) in [
        ([2, b, 0, 2], Some(true)),
        ([1, b, 0, 2], Some(false)),
        ([4, b, 3, 0], Some(true)),
        ([4, b, 4, 0], Some(false)),
        ([5, b, 4, negative], Some(true)),
        ([6, b, 4, negative], Some(false)),
        ([max, b, max, 0x8000_0000], Some(true)),
        ([max, b, 0, max], Some(false)),
        ([0, b, max, max], Some(false)),
        ([negative, 0, 0, 1], Some(false)),
        ([0, 0, negative, 1], Some(false)),
        ([3, 0, 0, 2], Some(false)),
        ([0, 0, 0, 0], None),
    ] {
        boolean_arguments(&mut e, a, id, &args, expected);
    }
}

#[test]
fn string_slice_code_points_get_chars_and_comparable_bridge_use_utf16() {
    use crate::java::bytecode::{Register, Returned};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    let source = e.new_utf16_string(&[0x0041, 0xd83d, 0xde42, 0xd800, 0x0042]).unwrap();
    let target = |name: &str, descriptor: &str| MemberReference {
        owner: "Ljava/lang/String;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let Some(Returned::Reference(suffix)) = super::invoke(
        &mut e,
        &target("substring", "(I)Ljava/lang/String;"),
        source,
        &[Register::Word(1)],
    )
    .unwrap() else {
        panic!("expected substring result");
    };
    assert_eq!(
        strings::contents(&e, suffix).unwrap().as_ref(),
        &[0xd83d, 0xde42, 0xd800, 0x0042]
    );
    assert_eq!(
        super::invoke(&mut e, &target("codePointAt", "(I)I"), source, &[Register::Word(1)])
            .unwrap(),
        Some(Returned::Word(0x1f642))
    );
    assert_eq!(
        super::invoke(
            &mut e,
            &target("codePointBefore", "(I)I"),
            source,
            &[Register::Word(3)],
        )
        .unwrap(),
        Some(Returned::Word(0x1f642))
    );
    assert_eq!(
        super::invoke(
            &mut e,
            &target("codePointCount", "(II)I"),
            source,
            &[Register::Word(0), Register::Word(5)],
        )
        .unwrap(),
        Some(Returned::Word(4))
    );
    assert_eq!(
        super::invoke(
            &mut e,
            &target("offsetByCodePoints", "(II)I"),
            source,
            &[Register::Word(1), Register::Word(2)],
        )
        .unwrap(),
        Some(Returned::Word(4))
    );
    let chars = arrays::allocate(&mut e, STRING, "[C", 5).unwrap();
    assert_eq!(
        super::invoke(
            &mut e,
            &target("getChars", "(II[CI)V"),
            source,
            &[
                Register::Word(1),
                Register::Word(4),
                Register::Reference(chars),
                Register::Word(1),
            ],
        )
        .unwrap(),
        Some(Returned::Void)
    );
    assert_eq!(arrays::get_char(&e, chars, 1).unwrap(), 0xd83d);
    assert_eq!(arrays::get_char(&e, chars, 2).unwrap(), 0xde42);
    assert_eq!(arrays::get_char(&e, chars, 3).unwrap(), 0xd800);
    let other = e.new_utf16_string(&[0xd83d, 0xde42]).unwrap();
    assert_eq!(
        super::invoke(
            &mut e,
            &MemberReference {
                owner: "Ljava/lang/Comparable;".into(),
                name: "compareTo".into(),
                descriptor: "(Ljava/lang/Object;)I".into(),
            },
            other,
            &[Register::Reference(source)],
        )
        .unwrap(),
        Some(Returned::Word(u32::from(0xd83d_u16) - u32::from(0x0041_u16)))
    );
    assert!(matches!(
        super::invoke(
            &mut e,
            &target("codePoints", "()Ljava/util/stream/IntStream;"),
            source,
            &[],
        ),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}

#[test]
fn object_get_class_reuses_jni_mirrors_for_each_receiver_kind() {
    let mut e = Engine::new().unwrap();
    let root = e.intern_class("java/lang/Object").unwrap();
    let id = lookup(&mut e, root, "getClass", "()Ljava/lang/Class;").unwrap();
    assert_ne!(id, 0);
    let s = e.new_string("sample").unwrap();
    let array = arrays::allocate(&mut e, STRING, "[I", 2).unwrap();
    let obj = crate::java::bootstrap::new_default(&mut e, STRING, "Ljava/lang/Object;").unwrap();
    for value in [s, array, root, obj] {
        let expected = dispatch(&mut e, 31, value, 0, 0).unwrap();
        assert_ne!(expected, 0);
        for slot in 34..=36 {
            assert_eq!(dispatch(&mut e, slot, value, id, 0).unwrap(), expected);
        }
        assert_eq!(dispatch(&mut e, 64, value, root, id).unwrap(), expected);
    }
    assert!(dispatch(&mut e, 34, 0, id, 0).is_err());
    assert!(dispatch(&mut e, 34, u64::MAX, id, 0).is_err());
}

#[test]
fn class_get_name_caches_binary_names_without_initializing_the_target() {
    use crate::java::{classes::State, types};
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/Class").unwrap();
    let id = lookup(&mut e, class, "getName", "()Ljava/lang/String;").unwrap();
    assert_ne!(id, 0);
    for (ty, expected) in [
        ("I", "int"),
        ("V", "void"),
        ("[[I", "[[I"),
        ("[[Ljava/lang/String;", "[[Ljava.lang.String;"),
        (
            "Landroid/app/AppComponentFactory;",
            "android.app.AppComponentFactory",
        ),
    ] {
        let mirror = types::resolve(&mut e, STRING, ty).unwrap();
        let result = dispatch(&mut e, 34, mirror, id, 0).unwrap();
        assert_eq!(
            String::from_utf16(&strings::contents(&e, result).unwrap()).unwrap(),
            expected
        );
        for slot in 35..=36 {
            assert_eq!(dispatch(&mut e, slot, mirror, id, 0).unwrap(), result);
        }
        assert_eq!(dispatch(&mut e, 64, mirror, class, id).unwrap(), result);
    }
    assert_eq!(
        e.java_methods.classes["android/app/AppComponentFactory"].state,
        State::Uninitialized
    );
    let wrong = e.new_string("fake mirror").unwrap();
    assert!(dispatch(&mut e, 34, wrong, id, 0).is_err());
}

#[test]
fn mirror_text_and_interface_flag_share_the_represented_type() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/Class").unwrap();
    let text = lookup(&mut e, class, "toString", "()Ljava/lang/String;").unwrap();
    let interface = lookup(&mut e, class, "isInterface", "()Z").unwrap();
    for (ty, expected, flag) in [
        ("Ljava/lang/Class;", "class java.lang.Class", 0),
        ("Ljava/lang/Runnable;", "interface java.lang.Runnable", 1),
        ("[[Ljava/lang/Runnable;", "class [[Ljava.lang.Runnable;", 0),
        ("I", "int", 0),
        ("V", "void", 0),
        ("[I", "class [I", 0),
    ] {
        let mirror = crate::java::types::resolve(&mut e, STRING, ty).unwrap();
        assert_eq!(dispatch(&mut e, 37, mirror, interface, 0).unwrap(), flag);
        for slot in 34..=36 {
            let result = dispatch(&mut e, slot, mirror, text, 0).unwrap();
            assert_eq!(
                String::from_utf16(&strings::contents(&e, result).unwrap()).unwrap(),
                expected
            );
        }
    }
}

#[test]
fn class_get_class_loader_preserves_mirrors_across_jni_calls() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/Class").unwrap();
    let id = lookup(&mut e, class, "getClassLoader", "()Ljava/lang/ClassLoader;").unwrap();
    assert_ne!(id, 0);
    let primitive = crate::java::types::resolve(&mut e, STRING, "I").unwrap();
    let boot = e.boot_class_loader().unwrap();
    for (mirror, expected) in [(primitive, 0), (class, boot)] {
        for slot in 34..=36 {
            assert_eq!(dispatch(&mut e, slot, mirror, id, 0).unwrap(), expected);
        }
        assert_eq!(dispatch(&mut e, 64, mirror, class, id).unwrap(), expected);
    }
    assert!(crate::java::instances::allocate(&mut e, STRING, "Ljava/lang/Class;").is_err());
}

#[test]
fn path_loader_reuses_its_definitions_and_delegates_to_boot_without_initializing() {
    use crate::java::{archive, classes::State, dex_file, values::Value};
    let mut e = dex_file::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    let (other, _) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let class = e.intern_class("java/lang/ClassLoader").unwrap();
    let method = lookup(
        &mut e,
        class,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
    )
    .unwrap();
    let boot = e.boot_class_loader().unwrap();
    let framework = e.new_string("android.app.AppComponentFactory").unwrap();
    let target = dispatch(&mut e, 34, boot, method, framework).unwrap();
    assert_eq!(
        dispatch(&mut e, 34, loader, method, framework).unwrap(),
        target
    );
    assert_eq!(
        e.java_methods.classes["android/app/AppComponentFactory"].state,
        State::Uninitialized
    );
    let app = e.new_string("test.Class").unwrap();
    assert!(dispatch(&mut e, 34, loader, method, app).is_err());
    assert!(!e.java_methods.classes.contains_key("test/Class"));
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
    let mirror = e.intern_class("test/Class").unwrap();
    assert!(dispatch(&mut e, 34, other, method, app).is_err());
    assert!(dispatch(&mut e, 34, boot, method, app).is_err());
    assert_eq!(dispatch(&mut e, 34, loader, method, app).unwrap(), mirror);
    e.close_apk_dex(dex).unwrap();
    assert_eq!(dispatch(&mut e, 34, loader, method, app).unwrap(), mirror);
    assert_eq!(
        e.java_methods.classes["test/Class"].state,
        State::Uninitialized
    );
    let key = (
        "java/lang/ClassLoader".into(),
        "parent".into(),
        "Ljava/lang/ClassLoader;".into(),
    );
    e.java_instances
        .values
        .get_mut(&loader)
        .unwrap()
        .fields
        .insert(key, Value::Reference(loader));
    assert!(dispatch(&mut e, 34, loader, method, framework).is_err());
    assert!(jni::pending(&e).is_none());
}

#[test]
fn boot_load_class_preserves_binary_names_and_keeps_application_classes_out() {
    use crate::java::classes::State;
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/ClassLoader").unwrap();
    let id = lookup(
        &mut e,
        class,
        "loadClass",
        "(Ljava/lang/String;)Ljava/lang/Class;",
    )
    .unwrap();
    let boot = e.boot_class_loader().unwrap();
    let target = "android/app/AppComponentFactory";
    for name in [
        "android.app.AppComponentFactory",
        "[[Ljava.lang.String;",
        "[I",
    ] {
        let input = e.new_string(name).unwrap();
        let mirror = dispatch(&mut e, 34, boot, id, input).unwrap();
        assert_eq!(mirror, e.intern_class(&name.replace('.', "/")).unwrap());
    }
    assert_eq!(e.java_methods.classes[target].state, State::Uninitialized);
    for name in [
        "test.Application",
        "[Ltest.Application;",
        "java/lang/Object",
        "[V",
        "",
    ] {
        let input = e.new_string(name).unwrap();
        assert!(dispatch(&mut e, 34, boot, id, input).is_err());
    }
    assert!(!e.classes.contains_key("test/Application"));
    assert!(!e.classes.contains_key("[Ltest/Application;"));
    assert!(jni::pending(&e).is_none());
}

#[test]
fn file_descriptor_release_transfers_owner_without_closing_or_recomputing_append() {
    use crate::java::values::Value;
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/io/FileDescriptor").unwrap();
    let set = lookup(&mut e, class, "setInt$", "(I)V").unwrap();
    let get = lookup(&mut e, class, "getInt$", "()I").unwrap();
    let valid = lookup(&mut e, class, "valid", "()Z").unwrap();
    let put_owner = lookup(&mut e, class, "setOwnerId$", "(J)V").unwrap();
    let owner = lookup(&mut e, class, "getOwnerId$", "()J").unwrap();
    let release = lookup(&mut e, class, "release$", "()Ljava/io/FileDescriptor;").unwrap();
    let fd =
        crate::java::bootstrap::new_default(&mut e, STRING, "Ljava/io/FileDescriptor;").unwrap();
    assert_eq!(dispatch(&mut e, 37, fd, valid, 0).unwrap(), 0);
    assert!(e.descriptors.set_status(1, true, false));
    dispatch(&mut e, 61, fd, set, 1).unwrap();
    let tag = 0xFFE1_3344_5566_7788;
    for (variant, arg) in argument_forms(&mut e, tag).into_iter().enumerate() {
        dispatch(&mut e, 61 + variant as u32, fd, put_owner, arg).unwrap();
        assert_eq!(dispatch(&mut e, 52, fd, owner, 0).unwrap(), tag);
    }
    let moved = dispatch(&mut e, 34, fd, release, 0).unwrap();
    assert_ne!(moved, fd);
    assert_eq!(dispatch(&mut e, 37, fd, valid, 0).unwrap(), 0);
    assert_eq!(dispatch(&mut e, 52, fd, owner, 0).unwrap(), 0);
    assert_eq!(dispatch(&mut e, 49, moved, get, 0).unwrap(), 1);
    assert_eq!(dispatch(&mut e, 52, moved, owner, 0).unwrap(), tag);
    let key = ("java/io/FileDescriptor".into(), "append".into(), "Z".into());
    assert_eq!(
        e.java_instances.values[&fd].fields[&key],
        Value::Boolean(true)
    );
    assert_eq!(
        e.java_instances.values[&moved].fields[&key],
        Value::Boolean(false)
    );
    assert!(e.descriptors.close(1));
    // valid() checks the stored number, not kernel descriptor liveness.
    assert_eq!(dispatch(&mut e, 37, moved, valid, 0).unwrap(), 1);
}

#[test]
fn copy_on_write_iterators_keep_independent_cursors_over_their_original_array() {
    use crate::java::{bootstrap::new_default, values::Value};
    const LIST: &str = "java/util/concurrent/CopyOnWriteArrayList";
    const ITER: &str = "java/util/concurrent/CopyOnWriteArrayList$COWIterator";
    const ARRAY: &str = "[Ljava/lang/Object;";

    fn check(e: &Engine, id: u64, snapshot: u64, cursor: i32) {
        let iterator = &e.java_instances.values[&id];
        assert_eq!(iterator.class, ITER);
        assert_eq!(
            iterator.fields[&(ITER.into(), "snapshot".into(), ARRAY.into())],
            Value::Reference(snapshot)
        );
        assert_eq!(
            iterator.fields[&(ITER.into(), "cursor".into(), "I".into())],
            Value::Int(cursor)
        );
    }

    let mut e = Engine::new().unwrap();
    let list = new_default(&mut e, LIST, "Ljava/util/concurrent/CopyOnWriteArrayList;").unwrap();
    let class = e.intern_class(LIST).unwrap();
    let interface = e.intern_class("java/util/Iterator").unwrap();
    let iterator = lookup(&mut e, class, "iterator", "()Ljava/util/Iterator;").unwrap();
    let has_next = lookup(&mut e, interface, "hasNext", "()Z").unwrap();
    let next = lookup(&mut e, interface, "next", "()Ljava/lang/Object;").unwrap();
    assert!(iterator != 0 && has_next != 0 && next != 0);

    let [first, third, replacement] =
        ["first", "third", "replacement"].map(|s| e.new_string(s).unwrap());
    let original = replace_cow_array(&mut e, list, &[first, 0, third]);
    let a = dispatch(&mut e, 34, list, iterator, 0).unwrap();
    let b = dispatch(&mut e, 35, list, iterator, 0).unwrap();
    assert_ne!(a, b);
    let current = replace_cow_array(&mut e, list, &[replacement]);
    let c = dispatch(&mut e, 36, list, iterator, 0).unwrap();
    check(&e, a, original, 0);
    check(&e, b, original, 0);
    check(&e, c, current, 0);
    assert_eq!(dispatch(&mut e, 36, c, next, 0).unwrap(), replacement);
    assert_eq!(dispatch(&mut e, 39, c, has_next, 0).unwrap(), 0);

    for (offset, expected) in [first, 0, third].into_iter().enumerate() {
        let variant = offset as u32;
        assert_eq!(dispatch(&mut e, 37 + variant, a, has_next, 0).unwrap(), 1);
        check(&e, a, original, offset as i32);
        assert_eq!(
            dispatch(&mut e, 34 + variant, a, next, 0).unwrap(),
            expected
        );
        // A null element consumes one position without setting a pending exception.
        assert_eq!(jni::pending(&e), None);
        check(&e, a, original, offset as i32 + 1);
        check(&e, b, original, 0);
    }

    let mut exceptions = HashSet::new();
    for variant in 0..3 {
        assert_eq!(dispatch(&mut e, 37 + variant, a, has_next, 0).unwrap(), 0);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(dispatch(&mut e, 34 + variant, a, next, 0).unwrap(), 0);
        let thrown = jni::pending(&e).unwrap();
        assert!(exceptions.insert(thrown));
        assert_eq!(
            e.java_instances.values[&thrown].class,
            "java/util/NoSuchElementException"
        );
        check(&e, a, original, 3);
        jni::call(&mut e, 17).unwrap();
    }
    assert_eq!(dispatch(&mut e, 37, b, has_next, 0).unwrap(), 1);
    assert_eq!(dispatch(&mut e, 34, b, next, 0).unwrap(), first);
    check(&e, b, original, 1);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn class_get_class_loader_keeps_the_bound_apk_loader_for_loaded_classes_and_arrays_after_close() {
    use super::super::file_jni_tests::{call, method as guest_method};
    use crate::java::{classes::State, dex_file, types};

    let mut e = dex_file::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let boot = e.boot_class_loader().unwrap();
    assert_ne!(loader, boot);
    let class = e.intern_class("java/lang/Class").unwrap();
    let method = guest_method(&mut e, class, "getClassLoader", "()Ljava/lang/ClassLoader;");
    let [app, matrix, strings] =
        ["Ltest/Class;", "[[Ltest/Class;", "[[Ljava/lang/String;"].map(|descriptor| {
            let mirror = types::resolve(&mut e, "test/Class", descriptor).unwrap();
            call(&mut e, 25, &[mirror])
        });
    assert_ne!(call(&mut e, 24, &[app, matrix]), 1);
    for closed in [false, true] {
        if closed {
            e.close_apk_dex(dex).unwrap();
        }
        // An array's defining loader follows its leaf component. Closing the
        // public DEX cookie must not invalidate already resolved mirrors.
        for (receiver, expected) in [(app, loader), (matrix, loader), (strings, boot)] {
            for slot in 34..=36 {
                let result = call(&mut e, slot, &[receiver, method, 0]);
                assert_eq!(jni::pending(&e), None);
                assert_eq!(call(&mut e, 232, &[result]), 1);
                assert_eq!(jni::resolve_reference(&e, result).unwrap(), expected);
                call(&mut e, 23, &[result]);
            }
        }
        assert_eq!(
            e.java_methods.classes["test/Class"].state,
            State::Uninitialized
        );
    }
}

#[test]
fn get_content_resolver_returns_the_context_field_through_guest_jni() {
    use super::super::file_jni_tests::{call, method as guest_method};
    use crate::java::{application::context_fixture, bootstrap, values::Value};

    const IMPL: &str = "android/app/ContextImpl";
    const CHILD: &str = "Landroid/app/ContextImpl$ApplicationContentResolver;";
    const RESOLVER: &str = "Landroid/content/ContentResolver;";
    let (mut e, _, _, _, _, context) = context_fixture();
    let app = bootstrap::new_default(&mut e, IMPL, "Landroid/app/Application;").unwrap();
    e.attach_application_context(app, context).unwrap();
    let field = (IMPL.into(), "mContentResolver".into(), CHILD.into());
    let Value::Reference(expected) = e.java_instances.values[&context].fields[&field] else {
        panic!("mContentResolver must be a reference");
    };
    assert_ne!(expected, 0);
    let resolver_class = e.intern_class("android/content/ContentResolver").unwrap();
    for (owner, receiver) in [
        ("android/content/Context", context),
        ("android/content/Context", app),
        ("android/content/ContextWrapper", app),
        (IMPL, context),
    ] {
        let class = e.intern_class(owner).unwrap();
        let id = guest_method(
            &mut e,
            class,
            "getContentResolver",
            &format!("(){RESOLVER}"),
        );
        let receiver = call(&mut e, 25, &[receiver]); // NewLocalRef
        for slot in 34..=36 {
            let result = call(&mut e, slot, &[receiver, id, 0]);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(call(&mut e, 232, &[result]), 1); // Local reference
            assert_eq!(jni::resolve_reference(&e, result).unwrap(), expected);
            assert_eq!(call(&mut e, 32, &[result, resolver_class]), 1); // IsInstanceOf
            call(&mut e, 23, &[result]); // DeleteLocalRef
        }
        call(&mut e, 23, &[receiver]);
    }

    let class = e.intern_class(IMPL).unwrap();
    let name = text(&mut e, "mContentResolver");
    let descriptor = text(&mut e, CHILD);
    assert!(matches!(
        dispatch(&mut e, 94, class, name, descriptor),
        Err(Error::JavaLinkingUnavailable(reason)) if reason == "bootstrap JNI hidden-API field policy"
    ));

    crate::java::constructors::assign(
        &mut e,
        context,
        IMPL,
        "mContentResolver",
        CHILD,
        Value::Reference(0),
    )
    .unwrap();
    let id = guest_method(
        &mut e,
        class,
        "getContentResolver",
        &format!("(){RESOLVER}"),
    );
    assert!(matches!(
        dispatch(&mut e, 34, context, id, 0),
        Err(Error::JavaLinkingUnavailable(reason))
            if reason == "ContextImpl without an initialized mContentResolver"
    ));
}

#[test]
fn get_bytes_uses_the_cached_android_default_and_returns_independent_arrays() {
    let mut e = Engine::new().unwrap();
    let default = method(&mut e, "getBytes", "()[B");
    let explicit = method(&mut e, "getBytes", "(Ljava/nio/charset/Charset;)[B");
    let receiver = e.new_utf16_string(&UNITS).unwrap();
    let expected = "A\0🙂?\u{ffff}".as_bytes();
    let mut seen = HashSet::new();
    for slot in 34..=36 {
        let id = dispatch(&mut e, slot, receiver, default, 0).unwrap();
        assert!(seen.insert(id));
        let bytes = arrays::byte_slice_mut(&mut e, id).unwrap();
        assert_eq!(bytes, expected);
        bytes[0] = 0;
    }
    let class = e.intern_class("java/nio/charset/Charset").unwrap();
    let name = text(&mut e, "defaultCharset");
    let desc = text(&mut e, "()Ljava/nio/charset/Charset;");
    let id = dispatch(&mut e, 113, class, name, desc).unwrap();
    let utf8 = dispatch(&mut e, 114, class, id, 0).unwrap();
    assert_ne!(utf8, 0);
    let name = e.new_string("UTF-8").unwrap();
    assert_eq!(
        crate::java::bootstrap::charset::for_name(&mut e, name).unwrap(),
        utf8
    );
    for (slot, arg) in (34..=36).zip(argument_forms(&mut e, utf8)) {
        let id = dispatch(&mut e, slot, receiver, explicit, arg).unwrap();
        assert!(seen.insert(id));
        assert_eq!(arrays::byte_slice_mut(&mut e, id).unwrap(), expected);
    }
}

#[test]
fn resources_reject_unlisted_members() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let class = e.intern_class("android/content/res/Resources").unwrap();
    let name = text(&mut e, "mResourcesImpl");
    let descriptor = text(&mut e, "Landroid/content/res/ResourcesImpl;");
    assert!(
        matches!(dispatch(&mut e,94,class,name,descriptor),Err(Error::JavaLinkingUnavailable(reason)) if reason=="bootstrap JNI hidden-API field policy")
    );
    assert!(
        !matches!(lookup(&mut e,class,"getImpl","()Landroid/content/res/ResourcesImpl;"),Ok(id) if id!=0)
    );
}

#[test]
fn package_queries_through_guest_jni() {
    use super::super::file_jni_tests::{call, method, string};
    use crate::java::{application::context_fixture, archive, native_methods::PACKAGE_INFO_SIG};
    let (mut e, _, _, _, _, context) = context_fixture();
    let (_dir, path, hash) = archive::tests::apk(&[("classes.dex", vec![])]);
    let mut archive = archive::Archive::open(&path, &hash).unwrap();
    archive.package_meta = Ok(droidvm_apk::ApkMeta {
        package: "example.app".into(),
        version_name: "4.2-beta".into(),
        version_code: 918,
        target_sdk_version: 34,
        apk_sha256: hash,
    });
    e.java_methods.archive = Some(std::sync::Arc::new(archive));
    let class = e.intern_class("android/content/Context").unwrap();
    let get = method(
        &mut e,
        class,
        "getPackageManager",
        "()Landroid/content/pm/PackageManager;",
    );
    let name = method(&mut e, class, "getPackageName", "()Ljava/lang/String;");
    let receiver = call(&mut e, 25, &[context]);
    let pkg = call(&mut e, 34, &[receiver, name]);
    assert_eq!(string(&mut e, pkg), "example.app");
    let pm = call(&mut e, 34, &[receiver, get]);
    let object = jni::resolve_reference(&e, pm).unwrap();
    assert_ne!(object, 0);
    assert_eq!(
        e.java_instances.values[&object].class,
        "android/app/ApplicationPackageManager"
    );
    for slot in 35..=36 {
        let result = call(&mut e, slot, &[receiver, get, 0]);
        assert_eq!(jni::resolve_reference(&e, result).unwrap(), object);
    }
    let class = e.intern_class("android/app/ContextImpl").unwrap();
    let field = text(&mut e, "mPackageManager");
    let desc = text(&mut e, "Landroid/content/pm/PackageManager;");
    assert!(matches!(
        dispatch(&mut e, 94, class, field, desc),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    let class = e.intern_class("android/content/pm/PackageManager").unwrap();
    let get = method(&mut e, class, "getPackageInfo", PACKAGE_INFO_SIG);
    let info = e.intern_class("android/content/pm/PackageInfo").unwrap();
    let array = e.alloc_data(16, 16).unwrap();
    e.write_u64(array, pkg).unwrap();
    e.write_u64(array + 8, 0).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, array).unwrap();
    for (slot, arg) in [(34, pkg), (35, list), (36, array)] {
        let result = call(&mut e, slot, &[pm, get, arg, 0]);
        assert_ne!(result, 0);
        for (field, expected) in [("packageName", "example.app"), ("versionName", "4.2-beta")] {
            let field = text(&mut e, field);
            let ty = text(&mut e, "Ljava/lang/String;");
            let id = call(&mut e, 94, &[info, field, ty]);
            let value = call(&mut e, 95, &[result, id]);
            assert_eq!(string(&mut e, value), expected);
        }
        let field = text(&mut e, "versionCode");
        let ty = text(&mut e, "I");
        let id = call(&mut e, 94, &[info, field, ty]);
        assert_eq!(call(&mut e, 100, &[result, id]), 918);
    }
    let other = e.new_string("absent.app").unwrap();
    let other = call(&mut e, 25, &[other]);
    assert_eq!(call(&mut e, 34, &[pm, get, other, 0]), 0);
    let exception = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&exception].class,
        crate::java::constructors::throwable::NAME_NOT_FOUND
    );
}

#[test]
fn enumeration_delegates_in_order_and_rejects_hidden_constructor() {
    use crate::java::bytecode::cow::{AS_LIST, COLLECTIONS, ENUM};
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(ENUM).unwrap();
    let more = lookup(&mut e, class, "hasMoreElements", "()Z").unwrap();
    let next = lookup(&mut e, class, "nextElement", "()Ljava/lang/Object;").unwrap();
    assert!(more != 0 && next != 0);
    let c = &e.java_methods.classes[ENUM].definition;
    assert_eq!(c.access_flags, 0x601);
    assert_eq!(c.methods.len(), 2);
    let elements = [
        e.new_string("one").unwrap(),
        0,
        e.new_string("two").unwrap(),
    ];
    let array = arrays::allocate(&mut e, AS_LIST, "[Ljava/lang/Object;", 3).unwrap();
    for (i, v) in elements.iter().enumerate() {
        arrays::put_reference(&mut e, array, i as i32, *v).unwrap();
    }
    let arrays = e.intern_class("java/util/Arrays").unwrap();
    let name = text(&mut e, "asList");
    let desc = text(&mut e, "([Ljava/lang/Object;)Ljava/util/List;");
    let as_list = dispatch(&mut e, 113, arrays, name, desc).unwrap();
    assert_ne!(as_list, 0);
    let list = dispatch(&mut e, 114, arrays, as_list, array).unwrap();
    assert_ne!(list, 0);
    assert!(dispatch(&mut e, 33, arrays, name, desc).is_err());
    let owner = e.intern_class(COLLECTIONS).unwrap();
    let name = text(&mut e, "enumeration");
    let desc = text(&mut e, "(Ljava/util/Collection;)Ljava/util/Enumeration;");
    let factory = dispatch(&mut e, 113, owner, name, desc).unwrap();
    assert_ne!(factory, 0);
    let obj = dispatch(&mut e, 114, owner, factory, list).unwrap();
    for element in elements {
        assert_eq!(dispatch(&mut e, 37, obj, more, 0).unwrap(), 1);
        assert_eq!(dispatch(&mut e, 34, obj, next, 0).unwrap(), element);
    }
    assert_eq!(dispatch(&mut e, 37, obj, more, 0).unwrap(), 0);
    let wrapper = e.intern_class("java/util/Collections$3").unwrap();
    let name = text(&mut e, "i");
    let descriptor = text(&mut e, "Ljava/util/Iterator;");
    assert!(
        matches!(dispatch(&mut e,94,wrapper,name,descriptor),Err(Error::JavaLinkingUnavailable(reason)) if reason=="bootstrap JNI hidden-API field policy")
    );
    lookup(&mut e, wrapper, "<init>", "(Ljava/util/Collection;)V").unwrap_err();
}
fn replace_cow_array(e: &mut Engine, list: u64, elements: &[u64]) -> u64 {
    use crate::java::{bytecode::cow::LIST, fields};
    use droidvm_apk::dex::MemberReference;
    const ARRAY: &str = "[Ljava/lang/Object;";
    let array = arrays::allocate(e, LIST, ARRAY, elements.len() as i32).unwrap();
    for (i, &element) in elements.iter().enumerate() {
        arrays::put_reference(e, array, i as i32, element).unwrap();
    }
    fields::write_instance(
        e,
        LIST,
        "setArray",
        &MemberReference {
            owner: format!("L{LIST};"),
            name: "array".into(),
            descriptor: ARRAY.into(),
        },
        2,
        list,
        fields::Operand::Reference(array),
    )
    .unwrap();
    array
}

#[test]
fn string_builder_length_answers_a_word_tracking_count() {
    // A caller that joins interface names asks `length() > 0` to decide whether
    // a separator is needed, so the dispatch has to answer a word, not a
    // reference, and has to follow `count` rather than the backing capacity.
    use crate::java::{builder, constructors, instances};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    let ctor = MemberReference {
        owner: "Ljava/lang/StringBuilder;".into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    let id = instances::allocate(&mut e, builder::OWNER, &ctor.owner).unwrap();
    assert!(constructors::invoke(&mut e, &ctor, id).unwrap());

    let target = MemberReference {
        owner: "Ljava/lang/StringBuilder;".into(),
        name: "length".into(),
        descriptor: builder::LENGTH.into(),
    };
    assert!(builder::declared(&e, builder::OWNER, "length", builder::LENGTH).unwrap());
    assert!(!builder::declared(&e, builder::OWNER, "length", "()J").unwrap());

    let ask = |e: &mut Engine| super::invoke(e, &target, id, &[]).unwrap().unwrap();
    assert_eq!(
        ask(&mut e),
        super::Returned::Word(0),
        "a fresh builder is empty"
    );
    for (piece, expected) in [("wlan0", 5_u32), (",", 6), ("eth0", 10), (",", 11)] {
        let text = e.new_string(piece).unwrap();
        assert_eq!(builder::append(&mut e, id, text).unwrap(), id);
        assert_eq!(ask(&mut e), super::Returned::Word(expected));
    }
    // The loop appended a trailing separator, matching what a caller that
    // checks `length()` before every append would leave behind.
    let joined = builder::to_string(&mut e, id).unwrap();
    assert_eq!(
        strings::contents(&e, joined).unwrap().as_ref(),
        "wlan0,eth0,".encode_utf16().collect::<Vec<_>>()
    );
    // Arguments are rejected rather than silently ignored.
    assert!(super::invoke(&mut e, &target, id, &[super::Register::Word(0)]).is_err());
}

#[test]
fn reflective_static_call_accepts_dex_null_words_for_both_parameters() {
    use super::{reflection_call, MemberReference, Reference, Returned, Word};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_debug_store_enabled(false).unwrap();
    e.configure_hardware_timeout(None).unwrap();
    let class = e.intern_class("android/app/ActivityThread").unwrap();
    let name = e.new_string("currentProcessName").unwrap();
    let query = MemberReference {
        owner: "Ljava/lang/Class;".into(),
        name: "getDeclaredMethod".into(),
        descriptor: "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;".into(),
    };
    let Some(Returned::Reference(method)) =
        reflection_call(&mut e, &query, class, &[Reference(name), Word(0)]).unwrap()
    else {
        panic!()
    };
    let invoke = MemberReference {
        owner: "Ljava/lang/reflect/Method;".into(),
        name: "invoke".into(),
        descriptor: "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;".into(),
    };
    let empty = arrays::allocate(&mut e, STRING, "[Ljava/lang/Object;", 0).unwrap();
    for args in [Word(0), Reference(empty)] {
        assert!(matches!(
            reflection_call(&mut e, &invoke, method, &[Word(0), args]),
            Ok(Some(Returned::Reference(0)))
        ));
    }
    assert!(reflection_call(&mut e, &invoke, method, &[Word(1), Word(0)]).is_err());
    assert!(reflection_call(&mut e, &invoke, method, &[Reference(0)]).is_err());
}

#[test]
fn class_is_assignable_from_reverses_the_jni_cast_query_without_initializing() {
    use crate::java::{classes::State, types};
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/Class").unwrap();
    let mid = lookup(&mut e, class, "isAssignableFrom", "(Ljava/lang/Class;)Z").unwrap();
    assert_ne!(mid, 0);
    for (target, source, result) in [
        ("Ljava/lang/Object;", "Ljava/lang/String;", 1),
        ("Ljava/lang/String;", "Ljava/lang/Object;", 0),
        ("Ljava/lang/CharSequence;", "Ljava/lang/String;", 1),
        ("Ljava/lang/Cloneable;", "[I", 1),
        ("[Ljava/lang/Object;", "[[I", 1),
        ("[Ljava/lang/Object;", "[I", 0),
        ("[I", "[J", 0),
        ("Ljava/lang/Object;", "I", 0),
        ("I", "I", 1),
        ("J", "I", 0),
        ("V", "V", 1),
        ("Landroid/content/Context;", "Landroid/app/Application;", 1),
        ("Landroid/app/Application;", "Landroid/content/Context;", 0),
    ] {
        let target = types::resolve(&mut e, STRING, target).unwrap();
        let source = types::resolve(&mut e, STRING, source).unwrap();
        with_argument(&mut e, 37, target, mid, source, Some(result));
    }
    assert_eq!(
        e.java_methods.classes["android/app/Application"].state,
        State::Uninitialized
    );
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn class_is_assignable_from_null_throws_for_each_receiver_kind() {
    use crate::java::types;
    for ty in [
        "Ljava/lang/Object;",
        "[I",
        "Ljava/lang/Cloneable;",
        "Ljava/lang/String;",
        "I",
    ] {
        let mut e = Engine::new().unwrap();
        let class = e.intern_class("java/lang/Class").unwrap();
        let target = types::resolve(&mut e, STRING, ty).unwrap();
        let mid = lookup(&mut e, class, "isAssignableFrom", "(Ljava/lang/Class;)Z").unwrap();
        assert_eq!(dispatch(&mut e, 37, target, mid, 0).unwrap(), 0);
        let exception = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&exception].class,
            "java/lang/NullPointerException"
        );
    }
}

#[test]
fn hash_map_contains_key_observes_null_values_and_class_identity() {
    use crate::java::{
        bootstrap::{hash_map, new_default},
        types,
    };
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let class = e.intern_class("java/util/HashMap").unwrap();
    let id = lookup(&mut e, class, "containsKey", "(Ljava/lang/Object;)Z").unwrap();
    assert_ne!(id, 0);
    let map = new_default(&mut e, STRING, "Ljava/util/HashMap;").unwrap();
    let target = e.intern_class(STRING).unwrap();
    with_argument(&mut e, 37, map, id, target, Some(0));
    assert!(!e.java_methods.identity_hashes.contains_key(&target));
    assert_eq!(hash_map::access(&mut e, map, target, Some(0)).unwrap(), 0);
    let hash = e.class_identity_hash(target).unwrap();
    let again = types::resolve(&mut e, STRING, "Ljava/lang/String;").unwrap();
    with_argument(&mut e, 37, map, id, again, Some(1));
    with_argument(&mut e, 37, map, id, class, Some(0));
    assert_eq!(e.class_identity_hash(again).unwrap(), hash);
    assert_eq!(hash_map::access(&mut e, map, target, None).unwrap(), 0);
    assert_eq!(
        hash_map::access(&mut e, map, again, Some(class)).unwrap(),
        0
    );
    assert_eq!(hash_map::access(&mut e, map, target, None).unwrap(), class);
    assert_eq!(hash_map::remove(&mut e, map, target).unwrap(), class);
    with_argument(&mut e, 37, map, id, target, Some(0));
}

#[test]
fn contains_key_is_read_only_across_collisions_and_null_values() {
    use crate::java::bootstrap::{hash_map, new_default};
    let mut e = Engine::new().unwrap();
    let map = new_default(&mut e, STRING, "Ljava/util/LinkedHashMap;").unwrap();
    let a = e.new_string("Aa").unwrap();
    let b = e.new_string("BB").unwrap();
    let equal = e.new_string("BB").unwrap();
    for key in [a, b, 0] {
        hash_map::access(&mut e, map, key, Some(0)).unwrap();
    }
    let state = e.java_instances.values[&map].fields.clone();
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/util/LinkedHashMap;".into(),
        name: "containsKey".into(),
        descriptor: "(Ljava/lang/Object;)Z".into(),
    };
    for arg in [super::Word(0), super::Reference(equal), super::Reference(a)] {
        assert_eq!(
            super::invoke(&mut e, &target, map, &[arg]).unwrap(),
            Some(super::Returned::Word(1))
        );
    }
    assert_eq!(e.java_instances.values[&map].fields, state);
}

#[test]
fn looper_thread_jni_reads_final_field_and_refuses_an_unconstructed_receiver() {
    let mut e = Engine::new().unwrap();
    let peer = jni::start_main(&mut e).unwrap();
    e.configure_queue_mode(
        crate::QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    let main = e.prepare_main_looper().unwrap();
    let class = e.intern_class("android/os/Looper").unwrap();
    let method = lookup(&mut e, class, "getThread", "()Ljava/lang/Thread;").unwrap();
    assert_ne!(method, 0);
    for slot in 34..=36 {
        assert_eq!(dispatch(&mut e, slot, main, method, 0).unwrap(), peer);
    }
    let empty =
        crate::java::instances::allocate(&mut e, "android/os/Looper", "Landroid/os/Looper;")
            .unwrap();
    assert!(dispatch(&mut e, 34, empty, method, 0).is_err());
}

#[test]
fn reference_get_is_inherited_and_reads_the_live_volatile_slot() {
    use crate::java::fields::{self, Operand};
    use droidvm_apk::dex::MemberReference;
    const OWNER: &str = "java/lang/ref/Reference";
    let mut e = Engine::new().unwrap();
    let weak = e.intern_class("java/lang/ref/WeakReference").unwrap();
    let inherited = lookup(&mut e, weak, "get", "()Ljava/lang/Object;").unwrap();
    let base = e.intern_class(OWNER).unwrap();
    let get = lookup(&mut e, base, "get", "()Ljava/lang/Object;").unwrap();
    assert_ne!(get, 0);
    assert_eq!(inherited, get);
    let ctor = lookup(&mut e, weak, "<init>", "(Ljava/lang/Object;)V").unwrap();
    let text = e.new_string("target").unwrap();
    let id = dispatch(&mut e, 28, weak, ctor, text).unwrap();
    for slot in 34..=36 {
        assert_eq!(dispatch(&mut e, slot, id, get, 0).unwrap(), text);
    }
    let field = |name: &str, ty: &str| MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    fields::write_instance(
        &mut e,
        OWNER,
        "clearReferent",
        &field("referent", "Ljava/lang/Object;"),
        2,
        id,
        Operand::Reference(0),
    )
    .unwrap();
    assert_eq!(dispatch(&mut e, 34, id, get, 0).unwrap(), 0);
    assert!(dispatch(&mut e, 34, text, get, 0).is_err());
    fields::write(
        &mut e,
        OWNER,
        "<clinit>",
        &field("slowPathEnabled", "Z"),
        3,
        Operand::Word(1),
    )
    .unwrap();
    assert!(matches!(
        dispatch(&mut e, 34, id, get, 0),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}

#[test]
fn atomic_reference_jni_compares_identity_and_preserves_null_in_all_argument_forms() {
    use crate::java::atomic::REFERENCE;
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(REFERENCE).unwrap();
    let constructor = lookup(&mut e, class, "<init>", "()V").unwrap();
    let get = lookup(&mut e, class, "get", "()Ljava/lang/Object;").unwrap();
    let cas = lookup(
        &mut e,
        class,
        "compareAndSet",
        "(Ljava/lang/Object;Ljava/lang/Object;)Z",
    )
    .unwrap();
    assert!(constructor != 0 && get != 0 && cas != 0);
    let id = dispatch(&mut e, 28, class, constructor, 0).unwrap();
    let first = e.new_string("same text").unwrap();
    let other = e.new_string("same text").unwrap();
    assert_ne!(first, other);
    e.uc.reg_write(RegisterARM64::X4, first).unwrap();
    assert_eq!(dispatch(&mut e, 37, id, cas, 0).unwrap(), 1);
    boolean_arguments(&mut e, id, cas, &[other, 0], Some(false));
    boolean_arguments(&mut e, id, cas, &[first, first], Some(true));
    for slot in 34..=36 {
        assert_eq!(dispatch(&mut e, slot, id, get, 0).unwrap(), first);
    }
    let saved = e.alloc_data(16, 16).unwrap();
    e.write_u64(saved, first).unwrap();
    e.write_u64(saved + 8, other).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list + 8, saved + 16).unwrap();
    e.write_u32(list + 24, (-16_i32) as u32).unwrap();
    assert_eq!(dispatch(&mut e, 38, id, cas, list).unwrap(), 1);
    assert_eq!(dispatch(&mut e, 34, id, get, 0).unwrap(), other);
    e.write_u64(saved, other).unwrap();
    e.write_u64(saved + 8, 0).unwrap();
    assert_eq!(dispatch(&mut e, 39, id, cas, saved).unwrap(), 1);
    assert_eq!(dispatch(&mut e, 34, id, get, 0).unwrap(), 0);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn hash_map_remove_returns_old_values_and_keeps_colliding_keys_reachable() {
    use crate::java::bootstrap::{hash_map, new_default};
    let mut e = Engine::new().unwrap();
    let desc = "(Ljava/lang/Object;)Ljava/lang/Object;";
    let class = e.intern_class("java/util/HashMap").unwrap();
    let method = lookup(&mut e, class, "remove", desc).unwrap();
    assert_ne!(method, 0);
    for owner in ["Ljava/util/HashMap;", "Ljava/util/LinkedHashMap;"] {
        let map = new_default(&mut e, STRING, owner).unwrap();
        let a = e.new_string("Aa").unwrap();
        let b = e.new_string("BB").unwrap();
        let equal = e.new_string("Aa").unwrap();
        for (key, value) in [(a, b), (b, 0), (0, a)] {
            hash_map::access(&mut e, map, key, Some(value)).unwrap();
        }
        let target = droidvm_apk::dex::MemberReference {
            owner: owner.into(),
            name: "remove".into(),
            descriptor: desc.into(),
        };
        assert_eq!(
            super::invoke(&mut e, &target, map, &[super::Reference(equal)]).unwrap(),
            Some(super::Returned::Reference(b))
        );
        assert!(!hash_map::contains_key(&mut e, map, a).unwrap());
        assert!(hash_map::contains_key(&mut e, map, b).unwrap());
        let before = e.java_instances.values[&map].fields.clone();
        with_argument(&mut e, 34, map, method, a, Some(0));
        assert_eq!(e.java_instances.values[&map].fields, before);
        assert_eq!(dispatch(&mut e, 34, map, method, b).unwrap(), 0);
        assert!(!hash_map::contains_key(&mut e, map, b).unwrap());
        assert_eq!(
            super::invoke(&mut e, &target, map, &[super::Word(0)]).unwrap(),
            Some(super::Returned::Reference(a))
        );
        assert!(!hash_map::contains_key(&mut e, map, 0).unwrap());
        if owner == "Ljava/util/LinkedHashMap;" {
            for end in ["head", "tail"] {
                assert_eq!(
                    e.java_instances.values[&map].fields[&(
                        "java/util/LinkedHashMap".into(),
                        end.into(),
                        "Ljava/util/LinkedHashMap$Entry;".into()
                    )],
                    crate::java::values::Value::Reference(0)
                );
            }
        }
    }
}

#[test]
fn reference_get_reads_a_thread_local_entry_before_and_after_removal() {
    const ENTRY: &str = "java/lang/ThreadLocal$ThreadLocalMap$Entry";
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let key = e.new_thread_local().unwrap();
    let value = e.new_string("payload").unwrap();
    e.thread_local_set(key, value).unwrap();
    let entry = e
        .java_instances
        .values
        .iter()
        .find_map(|(&id, o)| {
            (o.class == ENTRY
                && o.fields.get(&(
                    "java/lang/ref/Reference".into(),
                    "referent".into(),
                    "Ljava/lang/Object;".into(),
                )) == Some(&crate::java::values::Value::Reference(key)))
            .then_some(id)
        })
        .unwrap();
    let base = e.intern_class("java/lang/ref/Reference").unwrap();
    let get = lookup(&mut e, base, "get", "()Ljava/lang/Object;").unwrap();
    for owner in ["java/lang/ref/WeakReference", ENTRY] {
        let class = e.intern_class(owner).unwrap();
        assert_eq!(
            lookup(&mut e, class, "get", "()Ljava/lang/Object;").unwrap(),
            get
        );
    }
    for slot in 34..=36 {
        assert_eq!(dispatch(&mut e, slot, entry, get, 0).unwrap(), key);
    }
    e.thread_local_remove(key).unwrap();
    assert_eq!(dispatch(&mut e, 34, entry, get, 0).unwrap(), 0);

    let method = crate::java::bootstrap::reference::definition("java/lang/ref/Reference").unwrap();
    std::sync::Arc::make_mut(&mut e.java_methods.classes.get_mut(ENTRY).unwrap().definition)
        .methods
        .push(method);
    assert!(
        !crate::java::bootstrap::reference::declared(&e, ENTRY, "get", "()Ljava/lang/Object;")
            .unwrap()
    );
    assert!(dispatch(&mut e, 34, entry, get, 0).is_err());
}

#[test]
fn jni_long_value_of_reads_all_bits_and_shares_only_cached_identities() {
    use crate::java::boxed;
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(boxed::LONG).unwrap();
    let name = text(&mut e, "valueOf");
    let descriptor = text(&mut e, "(J)Ljava/lang/Long;");
    let id = dispatch(&mut e, 113, class, name, descriptor).unwrap();
    let read = lookup(&mut e, class, "longValue", "()J").unwrap();
    for value in [i64::MIN + 0x1234_5678, -129, -128, 127, 128, i64::MAX] {
        let mut identities = HashSet::new();
        for (slot, arg) in (114..=116).zip(argument_forms(&mut e, value as u64)) {
            let handle = dispatch(&mut e, slot, class, id, arg).unwrap();
            assert_eq!(
                dispatch(&mut e, slot - 62, handle, read, 0).unwrap(),
                value as u64
            );
            identities.insert(handle);
        }
        assert_eq!(
            identities.len(),
            if (-128..=127).contains(&value) { 1 } else { 3 }
        );
    }
}

#[test]
fn jni_map_interface_ids_dispatch_to_hash_map_storage() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let interface = e.intern_class("java/util/Map").unwrap();
    let map = crate::java::bootstrap::new_default(&mut e, STRING, "Ljava/util/HashMap;").unwrap();
    let key = e.new_string("key").unwrap();
    let value = e.new_string("value").unwrap();
    let one = "(Ljava/lang/Object;)Ljava/lang/Object;";
    let get = lookup(&mut e, interface, "get", one).unwrap();
    let put = lookup(
        &mut e,
        interface,
        "put",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    )
    .unwrap();
    let contains = lookup(&mut e, interface, "containsKey", "(Ljava/lang/Object;)Z").unwrap();
    let remove = lookup(&mut e, interface, "remove", one).unwrap();
    e.uc.reg_write(RegisterARM64::X4, value).unwrap();
    assert_eq!(dispatch(&mut e, 34, map, put, key).unwrap(), 0);
    with_argument(&mut e, 34, map, get, key, Some(value));
    with_argument(&mut e, 37, map, contains, key, Some(1));
    assert_eq!(dispatch(&mut e, 34, map, remove, key).unwrap(), value);
    assert_eq!(dispatch(&mut e, 37, map, contains, key).unwrap(), 0);
    assert!(dispatch(&mut e, 34, key, get, key).is_err());
    assert!(dispatch(&mut e, 64, map, interface, get).is_err());
}

#[test]
fn jni_char_sequence_resolves_the_actual_string_implementation() {
    let mut e = Engine::new().unwrap();
    let interface = e.intern_class("java/lang/CharSequence").unwrap();
    let s = e.new_utf16_string(&UNITS).unwrap();
    let length = lookup(&mut e, interface, "length", "()I").unwrap();
    let char_at = lookup(&mut e, interface, "charAt", "(I)C").unwrap();
    let to_string = lookup(&mut e, interface, "toString", "()Ljava/lang/String;").unwrap();
    assert_eq!(
        dispatch(&mut e, 49, s, length, 0).unwrap(),
        UNITS.len() as u64
    );
    with_argument(&mut e, 43, s, char_at, 2, Some(u64::from(UNITS[2])));
    assert_eq!(dispatch(&mut e, 34, s, to_string, 0).unwrap(), s);
    let slice = lookup(
        &mut e,
        interface,
        "subSequence",
        "(II)Ljava/lang/CharSequence;",
    )
    .unwrap();
    e.uc.reg_write(RegisterARM64::X4, 4).unwrap();
    let result = dispatch(&mut e, 34, s, slice, 1).unwrap();
    assert_eq!(
        strings::contents(&e, result).unwrap().as_ref(),
        &UNITS[1..4]
    );
    let name = text(&mut e, "length");
    let sig = text(&mut e, "()I");
    assert!(dispatch(&mut e, 113, interface, name, sig).is_err());
    assert!(dispatch(&mut e, 79, s, interface, length).is_err());
}

#[test]
fn context_loader_jni_uses_an_explicit_override_even_without_a_package_loader() {
    use super::super::file_jni_tests::{call, method as guest_method};
    use crate::java::{application::context_fixture, constructors::assign, values::Value};
    let (mut e, _, _, _, _, context) = context_fixture();
    let owner = e.intern_class("android/content/Context").unwrap();
    let method = guest_method(&mut e, owner, "getClassLoader", "()Ljava/lang/ClassLoader;");
    let loader = e.boot_class_loader().unwrap();
    assign(
        &mut e,
        context,
        "android/app/ContextImpl",
        "mClassLoader",
        "Ljava/lang/ClassLoader;",
        Value::Reference(loader),
    )
    .unwrap();
    for slot in 34..=36 {
        let result = call(&mut e, slot, &[context, method, 0]);
        assert_eq!(jni::resolve_reference(&e, result).unwrap(), loader);
    }
}
