//! Bootstrap constructors resolved through `GetMethodID` and invoked via JNI.
//! These fixtures need only the bootstrap classes, with no application APK.
use crate::java::{arrays, Key};
use crate::{jni, strings, Engine, Error, RegisterARM64};
use std::collections::HashSet;

const STRING: &str = "java/lang/String";
const BYTES: &str = "([BLjava/lang/String;)V";
const SLICE: &str = "([BIILjava/lang/String;)V";
const CHARS: &str = "([C)V";
const COPY: &str = "(Ljava/lang/String;)V";

fn text(e: &mut Engine, value: &str) -> u64 {
    let address = e.alloc_data(value.len() as u64 + 1, 8).unwrap();
    e.write(address, value.as_bytes()).unwrap();
    e.write(address + value.len() as u64, &[0]).unwrap();
    address
}

pub(super) fn lookup(e: &mut Engine, class: u64, descriptor: &str) -> Result<u64, Error> {
    let name = text(e, "<init>");
    let signature = text(e, descriptor);
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, name)?;
    e.uc.reg_write(RegisterARM64::X3, signature)?;
    e.set_ret(0)?;
    jni::call(e, 33)?;
    e.reg(0)
}

fn bytes(e: &mut Engine, input: &[u8]) -> u64 {
    let object = arrays::allocate(e, STRING, "[B", input.len() as i32).unwrap();
    for (index, byte) in input.iter().enumerate() {
        arrays::put_element(e, object, index as i32, "[B", &[*byte]).unwrap();
    }
    object
}

pub(super) fn dispatch(
    e: &mut Engine,
    slot: u32,
    class: u64,
    id: u64,
    x3: u64,
) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.uc.reg_write(RegisterARM64::X3, x3)?;
    e.set_ret(0)?;
    let before = e.objects.next;
    let result = jni::call(e, slot);
    if result.is_err() {
        assert_eq!(e.objects.next, before, "failure allocated a guest object");
        assert_eq!(e.reg(0).unwrap(), 0, "failure published a reference");
    }
    result?;
    e.reg(0)
}

fn construct(e: &mut Engine, slot: u32, class: u64, id: u64, args: &[u64]) -> Result<u64, Error> {
    if args.is_empty() {
        return dispatch(e, slot, class, id, 0);
    }
    if slot == 28 {
        for (&value, reg) in
            args[1..]
                .iter()
                .zip([RegisterARM64::X4, RegisterARM64::X5, RegisterARM64::X6])
        {
            e.uc.reg_write(reg, value)?;
        }
        return dispatch(e, slot, class, id, args[0]);
    }
    let arguments = e.alloc_data(8 * args.len() as u64, 16)?;
    for (index, value) in args.iter().enumerate() {
        e.write_u64(arguments + 8 * index as u64, *value)?;
    }
    if slot == 30 {
        return dispatch(e, slot, class, id, arguments);
    }
    assert_eq!(slot, 29);
    // AAPCS64 stack-only va_list. Its cursor belongs to the caller.
    let list = e.alloc_data(32, 16)?;
    e.write(list, &[0; 32])?;
    e.write_u64(list, arguments)?;
    let original = e.read(list, 32)?;
    let result = dispatch(e, slot, class, id, list);
    assert_eq!(e.read(list, 32)?, original);
    result
}

#[test]
fn weak_reference_stores_the_same_referent_and_a_null_queue() {
    use crate::java::{instances::Construction, values::Value};
    const REF: &str = "java/lang/ref/Reference";
    const WEAK: &str = "java/lang/ref/WeakReference";
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(WEAK).unwrap();
    let ctor = lookup(&mut e, class, "(Ljava/lang/Object;)V").unwrap();
    assert_ne!(ctor, 0);
    let element = e.new_string("referent").unwrap();
    for slot in 28..=30 {
        for id in [element, 0] {
            let object = construct(&mut e, slot, class, ctor, &[id]).unwrap();
            let value = &e.java_instances.values[&object];
            assert_eq!(value.construction, Construction::Complete);
            assert_eq!(value.class, WEAK);
            for owner in ["java/lang/Object", REF, WEAK] {
                assert!(value.constructed_owners.contains(owner));
            }
            assert_eq!(
                value.fields[&(REF.into(), "referent".into(), "Ljava/lang/Object;".into())],
                Value::Reference(id)
            );
            assert_eq!(
                value.fields[&(
                    REF.into(),
                    "queue".into(),
                    "Ljava/lang/ref/ReferenceQueue;".into()
                )],
                Value::Reference(0)
            );
        }
        assert!(construct(&mut e, slot, class, ctor, &[u64::MAX]).is_err());
    }
}

#[test]
fn pending_exception_blocks_new_object_until_cleared() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let id = lookup(&mut e, class, COPY).unwrap();
    let source = e.new_string("original").unwrap();
    let original = crate::java::constructors::throwable::no_such_method(&mut e, "missing").unwrap();
    jni::raise(&mut e, original).unwrap();
    for slot in 28..=30 {
        assert!(matches!(
            construct(&mut e, slot, class, id, &[source]),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(original));
    }
    // Even an unreadable va_list or jvalue array must be ignored.
    for slot in 29..=30 {
        assert!(matches!(
            dispatch(&mut e, slot, class, id, 0),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(original));
    }
    jni::call(&mut e, 17).unwrap();
    let copy = construct(&mut e, 28, class, id, &[source]).unwrap();
    assert_ne!(copy, source);
    assert_eq!(
        strings::contents(&e, copy).unwrap(),
        strings::contents(&e, source).unwrap()
    );
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn only_declared_string_constructor_ids_are_discoverable_and_stable_without_an_apk() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let mut ids = HashSet::new();
    for descriptor in [
        "()V",
        "([B)V",
        "([BB)V",
        "([BI)V",
        "([BII)V",
        "([BIII)V",
        SLICE,
        BYTES,
        "([BIILjava/nio/charset/Charset;)V",
        "([BLjava/nio/charset/Charset;)V",
        CHARS,
        "([CII)V",
        "(II[C)V",
        COPY,
        "(Ljava/lang/StringBuffer;)V",
        "([III)V",
        "(Ljava/lang/StringBuilder;)V",
    ] {
        let id = lookup(&mut e, class, descriptor).unwrap();
        assert_ne!(id, 0, "{descriptor}");
        assert!(ids.insert(id), "{descriptor}");
        assert_eq!(lookup(&mut e, class, descriptor).unwrap(), id);
    }
    assert_eq!(ids.len(), 17);
    let count = e.java_methods.ids.len();
    for unknown in [
        "(Z)V",
        "([BLjava/lang/Object;)V",
        "(I)V",
        "()Ljava/lang/String;",
    ] {
        assert!(lookup(&mut e, class, unknown).is_err());
    }
    assert_eq!(e.java_methods.ids.len(), count);
}

#[test]
fn named_utf8_and_byte_slices_use_exact_lengths_on_all_three_abis() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let whole = lookup(&mut e, class, BYTES).unwrap();
    let slice = lookup(&mut e, class, SLICE).unwrap();
    let input = "x\0中🙂y".as_bytes();
    let data = bytes(&mut e, input);
    let charset = e.new_string("UTF-8").unwrap();
    let mut outputs = HashSet::new();
    for slot in 28..=30 {
        let result = construct(&mut e, slot, class, whole, &[data, charset]).unwrap();
        assert!(outputs.insert(result));
        assert_eq!(
            &*strings::contents(&e, result).unwrap(),
            &[0x78, 0, 0x4e2d, 0xd83d, 0xde42, 0x79]
        );
        // Ignore the high half of jint, including when the value occupies a jvalue.
        let args = [data, 0xfeed_face_0000_0001, 0xdead_beef_0000_0008, charset];
        let part = construct(&mut e, slot, class, slice, &args).unwrap();
        assert!(outputs.insert(part));
        assert_eq!(
            &*strings::contents(&e, part).unwrap(),
            &[0, 0x4e2d, 0xd83d, 0xde42]
        );
        let empty = construct(
            &mut e,
            slot,
            class,
            slice,
            &[data, input.len() as u64, 0, charset],
        )
        .unwrap();
        assert!(outputs.insert(empty));
        assert!(strings::contents(&e, empty).unwrap().is_empty());
        assert_eq!(arrays::primitive_bytes(&e, data).unwrap(), input);
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn variadic_slice_uses_saved_general_registers_then_spilled_stack_slots() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let id = lookup(&mut e, class, SLICE).unwrap();
    let data = bytes(&mut e, b".AB.");
    let charset = e.new_string("UTF-8").unwrap();
    let gp = e.alloc_data(16, 16).unwrap();
    e.write_u64(gp, data).unwrap();
    e.write_u64(gp + 8, 0xaaaa_aaaa_0000_0001).unwrap();
    let stack = e.alloc_data(16, 16).unwrap();
    e.write_u64(stack, 0xbbbb_bbbb_0000_0002).unwrap();
    e.write_u64(stack + 8, charset).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, stack).unwrap();
    e.write_u64(list + 8, gp + 16).unwrap();
    e.write_u32(list + 24, (-16_i32) as u32).unwrap();
    let before = e.read(list, 32).unwrap();
    let first = dispatch(&mut e, 29, class, id, list).unwrap();
    let second = dispatch(&mut e, 29, class, id, list).unwrap();
    assert_ne!(first, second);
    for object in [first, second] {
        assert_eq!(&*strings::contents(&e, object).unwrap(), &[0x41, 0x42]);
    }
    assert_eq!(e.read(list, 32).unwrap(), before);
}

#[test]
fn empty_char_and_copy_constructors_allocate_distinct_strings_preserving_surrogates() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let empty_id = lookup(&mut e, class, "()V").unwrap();
    let chars_id = lookup(&mut e, class, CHARS).unwrap();
    let copy_id = lookup(&mut e, class, COPY).unwrap();
    let units = [0xd800, 0, 0xdc00, 0x20ac];
    let chars = arrays::from_chars(&mut e, STRING, &units).unwrap();
    let original = e.intern_utf16_string(&units).unwrap();
    let literal = e.intern_utf16_string(&[]).unwrap();
    let mut seen = HashSet::from([original, literal]);
    for slot in 28..=30 {
        let empty = construct(&mut e, slot, class, empty_id, &[]).unwrap();
        assert!(seen.insert(empty));
        assert!(strings::contents(&e, empty).unwrap().is_empty());
        for (id, source) in [(chars_id, chars), (copy_id, original)] {
            let result = construct(&mut e, slot, class, id, &[source]).unwrap();
            assert!(seen.insert(result));
            assert_eq!(&*strings::contents(&e, result).unwrap(), &units);
        }
    }
    arrays::set_char(&mut e, chars, 0, 65).unwrap();
    for object in seen {
        let content = strings::contents(&e, object).unwrap();
        if !content.is_empty() {
            assert_eq!(&*content, &units);
        }
    }
}

#[test]
fn mismatched_class_unknown_id_and_registered_non_constructor_do_not_publish() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let other = e.intern_class("java/lang/Object").unwrap();
    let id = lookup(&mut e, class, "()V").unwrap();
    // A known non-constructor ID is different from a foreign or null ID.
    let method = 0x1fff_ffff;
    e.java_methods.ids.insert(
        Key {
            class: STRING.into(),
            name: "length".into(),
            descriptor: "()I".into(),
            is_static: false,
        },
        method,
    );
    for slot in 28..=30 {
        for (owner, bad_id) in [
            (other, id),
            (0, id),
            (class, 0),
            (class, u64::MAX),
            (class, method),
        ] {
            assert!(dispatch(&mut e, slot, owner, bad_id, 0).is_err());
        }
    }
}

#[test]
fn invalid_arguments_and_bad_native_lists_never_create_a_result() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let named = lookup(&mut e, class, BYTES).unwrap();
    let slice = lookup(&mut e, class, SLICE).unwrap();
    let chars_id = lookup(&mut e, class, CHARS).unwrap();
    let copy = lookup(&mut e, class, COPY).unwrap();
    let data = bytes(&mut e, b"abc");
    let charset = e.new_string("UTF-8").unwrap();
    let unknown = e.new_string("x-no-encoding").unwrap();
    let chars = arrays::from_chars(&mut e, STRING, &[65]).unwrap();
    for slot in 28..=30 {
        for args in [
            [0, charset],
            [data, 0],
            [chars, charset],
            [data, data],
            [data, unknown],
            [u64::MAX, charset],
        ] {
            let result = construct(&mut e, slot, class, named, &args);
            assert!(result.is_err() || jni::pending(&e).is_some());
            if jni::pending(&e).is_some() {
                jni::call(&mut e, 17).unwrap();
            }
        }
        for (offset, count) in [
            (4, 0),
            (3, 1),
            (1, 3),
            (u32::MAX, 1),
            (0, u32::MAX),
            (1, i32::MAX as u32),
        ] {
            let args = [data, u64::from(offset), u64::from(count), charset];
            let result = construct(&mut e, slot, class, slice, &args);
            assert!(result.is_err() || jni::pending(&e).is_some());
            if jni::pending(&e).is_some() {
                jni::call(&mut e, 17).unwrap();
            }
        }
        for (id, arg) in [(chars_id, 0), (chars_id, data), (copy, 0), (copy, chars)] {
            let result = construct(&mut e, slot, class, id, &[arg]);
            assert!(result.is_err() || jni::pending(&e).is_some());
            if jni::pending(&e).is_some() {
                jni::call(&mut e, 17).unwrap();
            }
        }
    }
    for slot in [29, 30] {
        for pointer in [0, u64::MAX] {
            assert!(dispatch(&mut e, slot, class, named, pointer).is_err());
        }
    }
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}

#[test]
fn same_width_operands_dispatch_by_declared_constructor_and_data_kind() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(STRING).unwrap();
    let b = bytes(&mut e, &[0x41, 0xc2, 0xa2]);
    let c = arrays::from_chars(&mut e, STRING, &[65, 0xdc00, 66]).unwrap();
    let points = arrays::allocate(&mut e, STRING, "[I", 3).unwrap();
    for (i, v) in [65_u32, 0x1f642, 0xd800].into_iter().enumerate() {
        arrays::put_element(&mut e, points, i as i32, "[I", &v.to_le_bytes()).unwrap();
    }
    for (descriptor, args, units) in [
        ("([B)V", vec![b], vec![65, 0xa2]),
        ("([BII)V", vec![b, 1, 2], vec![0xa2]),
        ("([BI)V", vec![b, 1], vec![0x141, 0x1c2, 0x1a2]),
        ("([BIII)V", vec![b, 1, 1, 1], vec![0x1c2]),
        ("([CII)V", vec![c, 1, 2], vec![0xdc00, 66]),
        ("([III)V", vec![points, 1, 2], vec![0xd83d, 0xde42, 0xd800]),
    ] {
        let id = lookup(&mut e, class, descriptor).unwrap();
        for slot in 28..=30 {
            let s = construct(&mut e, slot, class, id, &args).unwrap();
            assert_eq!(
                &*strings::contents(&e, s).unwrap(),
                units,
                "{descriptor}, slot {slot}"
            );
        }
    }
}

#[test]
fn throwable_constructors_preserve_message_identity_and_do_not_raise() {
    use crate::java::values::Value;
    let mut e = Engine::new().unwrap();
    let message = e.new_utf16_string(&[0, 0xd800, 0xffff]).unwrap();
    let wrong = bytes(&mut e, b"x");
    for leaf in [
        "java/lang/NoSuchFieldError",
        "java/lang/NoSuchMethodError",
        "java/lang/ClassNotFoundException",
        "java/lang/IllegalArgumentException",
        "java/lang/IllegalThreadStateException",
        "java/lang/IllegalMonitorStateException",
        "java/lang/InterruptedException",
        "java/lang/ArrayStoreException",
        "java/lang/ArrayIndexOutOfBoundsException",
        "java/lang/StringIndexOutOfBoundsException",
        "android/database/StaleDataException",
    ] {
        let class = e.intern_class(leaf).unwrap();
        let empty = lookup(&mut e, class, "()V").unwrap();
        let string = lookup(&mut e, class, COPY).unwrap();
        assert_ne!(empty, string);
        assert_eq!(lookup(&mut e, class, COPY).unwrap(), string);
        for slot in 28..=30 {
            assert!(construct(&mut e, slot, class, string, &[wrong]).is_err());
            for (id, args, expected) in [
                (empty, &[][..], 0),
                (string, &[0][..], 0),
                (string, &[message][..], message),
            ] {
                let object = construct(&mut e, slot, class, id, args).unwrap();
                assert!(crate::java::is_throwable(&mut e, object).unwrap());
                let instance = &e.java_instances.values[&object];
                assert_eq!(instance.class, leaf);
                let key = (
                    "java/lang/Throwable".into(),
                    "detailMessage".into(),
                    "Ljava/lang/String;".into(),
                );
                assert_eq!(instance.fields[&key], Value::Reference(expected));
                assert_eq!(jni::pending(&e), None);
            }
        }
    }
}

#[test]
fn pinned_constructors_reject_invalid_boolean_and_untrusted_class_before_allocation() {
    let mut e = Engine::new().unwrap();
    let owner = "java/util/concurrent/atomic/AtomicBoolean";
    let class = e.intern_class(owner).unwrap();
    let id = lookup(&mut e, class, "(Z)V").unwrap();
    for slot in 28..=30 {
        assert!(construct(&mut e, slot, class, id, &[2]).is_err());
    }
    e.java_methods
        .classes
        .get_mut(owner)
        .unwrap()
        .bootstrap_shape = None;
    assert!(lookup(&mut e, class, "()V").is_err());
    assert!(dispatch(&mut e, 28, class, id, 1).is_err());
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn object_and_sparse_array_constructors_finish_the_pinned_chain() {
    use crate::java::instances::Construction;
    let mut e = Engine::new().unwrap();
    for owner in ["java/lang/Object", "android/util/SparseArray"] {
        let class = e.intern_class(owner).unwrap();
        let method = lookup(&mut e, class, "()V").unwrap();
        let mut identities = HashSet::new();
        for slot in 28..=30 {
            let id = dispatch(&mut e, slot, class, method, 0).unwrap();
            assert!(identities.insert(id));
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.construction, Construction::Complete);
            assert!(instance.constructed_owners.contains(owner));
            assert!(instance.constructed_owners.contains("java/lang/Object"));
        }
    }
}

#[test]
fn atomic_integer_preserves_signed_initial_value_on_all_jni_paths() {
    use crate::java::values::Value;
    let mut e = Engine::new().unwrap();
    let owner = "java/util/concurrent/atomic/AtomicInteger";
    let class = e.intern_class(owner).unwrap();
    let ctor = lookup(&mut e, class, "(I)V").unwrap();
    assert_ne!(ctor, 0);
    for slot in 28..=30 {
        for n in [i32::MIN, -1, 0, 1, i32::MAX] {
            let arg = 0xdead_beef_0000_0000 | u64::from(n as u32);
            let id = construct(&mut e, slot, class, ctor, &[arg]).unwrap();
            let instance = &e.java_instances.values[&id];
            assert!(instance.constructed_owners.contains("java/lang/Number"));
            assert_eq!(
                instance.fields[&(owner.into(), "value".into(), "I".into())],
                Value::Int(n)
            );
        }
    }
}

#[test]
fn input_stream_retains_standard_descriptor_and_owns_independent_helpers() {
    use crate::java::{
        classes::{self, State},
        instances::Construction,
        values::Value,
    };
    let mut e = Engine::new().unwrap();
    let stream = "java/io/FileInputStream";
    let class = e.intern_class(stream).unwrap();
    let ctor = lookup(&mut e, class, "(Ljava/io/FileDescriptor;)V").unwrap();
    classes::initialize_engine(&mut e, "java/io/FileDescriptor", 1).unwrap();
    let Value::Reference(fd) = e.java_methods.classes["java/io/FileDescriptor"].fields
        [&("in".into(), "Ljava/io/FileDescriptor;".into())]
    else {
        panic!()
    };
    let mut helpers = HashSet::new();
    for slot in 28..=30 {
        let id = construct(&mut e, slot, class, ctor, &[fd]).unwrap();
        let instance = &e.java_instances.values[&id];
        assert!(instance.finalizer.is_some());
        assert_eq!(instance.construction, Construction::Complete);
        let get =
            |field: &str, ty: &str| &instance.fields[&(stream.into(), field.into(), ty.into())];
        assert_eq!(get("fd", "Ljava/io/FileDescriptor;"), &Value::Reference(fd));
        assert_eq!(get("isFdOwner", "Z"), &Value::Boolean(false));
        for (field, ty) in [
            ("guard", "Ldalvik/system/CloseGuard;"),
            ("closeLock", "Ljava/lang/Object;"),
            ("tracker", "Llibcore/io/IoTracker;"),
        ] {
            let &Value::Reference(object) = get(field, ty) else {
                panic!()
            };
            assert_ne!(object, 0);
            assert!(helpers.insert(object));
            if field == "tracker" {
                let fields = &e.java_instances.values[&object].fields;
                let kind = "Llibcore/io/IoTracker$Mode;";
                assert_eq!(
                    fields[&("libcore/io/IoTracker".into(), "mode".into(), kind.into())],
                    e.java_methods.classes["libcore/io/IoTracker$Mode"].fields
                        [&("READ".into(), kind.into())]
                );
                assert_eq!(
                    fields[&("libcore/io/IoTracker".into(), "isOpen".into(), "Z".into())],
                    Value::Boolean(true)
                );
            }
        }
    }
    assert_eq!(
        e.java_methods.classes["dalvik/system/CloseGuard$Reporter"].state,
        State::Initialized
    );
    assert!(e.descriptors.get(0).is_some());
}

#[test]
fn null_descriptor_raises_guest_exception_and_preserves_registered_stream() {
    let mut e = Engine::new().unwrap();
    let stream = "java/io/FileInputStream";
    let class = e.intern_class(stream).unwrap();
    let ctor = lookup(&mut e, class, "(Ljava/io/FileDescriptor;)V").unwrap();
    assert_eq!(construct(&mut e, 28, class, ctor, &[0]).unwrap(), 0);
    let exception = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&exception].class,
        "java/lang/NullPointerException"
    );
    let failed = e
        .java_instances
        .values
        .values()
        .find(|o| o.class == stream)
        .unwrap();
    assert_eq!(
        failed.construction,
        crate::java::instances::Construction::Failed
    );
    assert!(failed.finalizer.is_some());
}

#[test]
fn buffered_standard_input_uses_explicit_128_byte_buffers_or_the_class_default() {
    use crate::java::{classes, values::Value};
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, "java/io/FileDescriptor", 1).unwrap();
    let Value::Reference(fd) = e.java_methods.classes["java/io/FileDescriptor"].fields
        [&("in".into(), "Ljava/io/FileDescriptor;".into())]
    else {
        panic!()
    };
    let raw = e.intern_class("java/io/FileInputStream").unwrap();
    let input_ctor = lookup(&mut e, raw, "(Ljava/io/FileDescriptor;)V").unwrap();
    let input = construct(&mut e, 28, raw, input_ctor, &[fd]).unwrap();
    let stream = "java/io/BufferedInputStream";
    let class = e.intern_class(stream).unwrap();
    let default = lookup(&mut e, class, "(Ljava/io/InputStream;)V").unwrap();
    let sized = lookup(&mut e, class, "(Ljava/io/InputStream;I)V").unwrap();
    let mut buffers = HashSet::new();
    for slot in 28..=30 {
        for (method, args, len) in [(default, vec![input], 8192), (sized, vec![input, 128], 128)] {
            let id = construct(&mut e, slot, class, method, &args).unwrap();
            let object = &e.java_instances.values[&id];
            assert_eq!(
                object.fields[&(
                    "java/io/FilterInputStream".into(),
                    "in".into(),
                    "Ljava/io/InputStream;".into()
                )],
                Value::Reference(input)
            );
            assert_eq!(
                object.fields[&(stream.into(), "markpos".into(), "I".into())],
                Value::Int(-1)
            );
            let Value::Reference(buf) = object.fields[&(stream.into(), "buf".into(), "[B".into())]
            else {
                panic!()
            };
            assert!(buffers.insert(buf));
            assert_eq!(arrays::primitive_bytes(&e, buf).unwrap(), vec![0; len]);
        }
    }
    assert_eq!(construct(&mut e, 28, class, sized, &[input, 0]).unwrap(), 0);
    let exception = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&exception].class,
        "java/lang/IllegalArgumentException"
    );
}

mod output_streams {
    use super::*;
    use crate::java::{classes, instances::Construction, values::Value};

    const FD: &str = "java/io/FileDescriptor";
    const FD_T: &str = "Ljava/io/FileDescriptor;";
    const FILE: &str = "java/io/FileOutputStream";
    const FILTER: &str = "java/io/FilterOutputStream";
    const BUFFERED: &str = "java/io/BufferedOutputStream";
    const OUTPUT: &str = "Ljava/io/OutputStream;";
    const OBJ: &str = "Ljava/lang/Object;";
    const WRAP: &str = "(Ljava/io/OutputStream;)V";
    const SIZED: &str = "(Ljava/io/OutputStream;I)V";

    fn ctor(e: &mut Engine, owner: &str, descriptor: &str) -> (u64, u64) {
        let class = e.intern_class(owner).unwrap();
        let id = lookup(e, class, descriptor).unwrap();
        assert_ne!(id, 0);
        (class, id)
    }

    fn descriptor(e: &mut Engine, name: &str) -> u64 {
        classes::initialize_engine(e, FD, 1).unwrap();
        let Value::Reference(id) = e.java_methods.classes[FD].fields[&(name.into(), FD_T.into())]
        else {
            panic!("missing standard descriptor");
        };
        id
    }

    fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Value {
        e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())].clone()
    }

    fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
        let Value::Reference(value) = field(e, id, owner, name, ty) else {
            panic!("expected {owner}.{name} reference");
        };
        value
    }

    fn check_finalizer(e: &Engine, stream: u64) {
        let node = e.java_instances.values[&stream].finalizer.unwrap();
        assert_eq!(
            e.java_instances.values[&node].class,
            "java/lang/ref/FinalizerReference"
        );
        assert_eq!(
            reference(e, node, "java/lang/ref/Reference", "referent", OBJ),
            stream
        );
        assert_eq!(
            reference(e, node, "java/lang/ref/FinalizerReference", "zombie", OBJ),
            0
        );
    }

    #[test]
    fn standard_outputs_borrow_descriptors_and_register_independent_finalizers_and_helpers() {
        let mut e = Engine::new().unwrap();
        let (class, method) = ctor(&mut e, FILE, "(Ljava/io/FileDescriptor;)V");
        let mut helpers = HashSet::new();
        for (name, number) in [("out", 1), ("err", 2)] {
            let fd = descriptor(&mut e, name);
            for slot in 28..=30 {
                let stream = construct(&mut e, slot, class, method, &[fd]).unwrap();
                let object = &e.java_instances.values[&stream];
                assert_eq!(object.construction, Construction::Complete);
                assert!(object.constructed_owners.contains("java/io/OutputStream"));
                check_finalizer(&e, stream);
                assert_eq!(reference(&e, stream, FILE, "fd", FD_T), fd);
                assert_eq!(
                    field(&e, stream, FILE, "isFdOwner", "Z"),
                    Value::Boolean(false)
                );
                assert_eq!(
                    field(&e, stream, FILE, "closed", "Z"),
                    Value::Boolean(false)
                );
                assert_eq!(reference(&e, stream, FILE, "path", "Ljava/lang/String;"), 0);
                assert_eq!(
                    reference(
                        &e,
                        stream,
                        FILE,
                        "channel",
                        "Ljava/nio/channels/FileChannel;"
                    ),
                    0
                );
                let lock = reference(&e, stream, FILE, "closeLock", OBJ);
                let guard = reference(&e, stream, FILE, "guard", "Ldalvik/system/CloseGuard;");
                let tracker = reference(&e, stream, FILE, "tracker", "Llibcore/io/IoTracker;");
                for id in [lock, guard, tracker] {
                    assert_ne!(id, 0);
                    assert!(helpers.insert(id));
                }
                assert_eq!(e.java_instances.values[&lock].class, "java/lang/Object");
                assert_eq!(
                    reference(
                        &e,
                        guard,
                        "dalvik/system/CloseGuard",
                        "closerNameOrAllocationInfo",
                        OBJ
                    ),
                    0
                );
                let ty = "Llibcore/io/IoTracker$Mode;";
                assert_eq!(
                    field(&e, tracker, "libcore/io/IoTracker", "mode", ty),
                    e.java_methods.classes["libcore/io/IoTracker$Mode"].fields
                        [&("READ".into(), ty.into())]
                );
                assert_eq!(
                    field(&e, tracker, "libcore/io/IoTracker", "isOpen", "Z"),
                    Value::Boolean(true)
                );
            }
            assert_eq!(field(&e, fd, FD, "descriptor", "I"), Value::Int(number));
            assert_eq!(field(&e, fd, FD, "ownerId", "J"), Value::Long(0));
            assert!(e.descriptors.get(number).is_some());
        }
    }

    #[test]
    fn output_filters_and_buffers_own_distinct_locks_and_preserve_the_wrapped_stream() {
        let mut e = Engine::new().unwrap();
        let (file, open) = ctor(&mut e, FILE, "(Ljava/io/FileDescriptor;)V");
        let (filter, wrap) = ctor(&mut e, FILTER, WRAP);
        let (buffered, default) = ctor(&mut e, BUFFERED, WRAP);
        let sized = lookup(&mut e, buffered, SIZED).unwrap();
        let mut locks = HashSet::new();
        let mut buffers = HashSet::new();
        for name in ["out", "err"] {
            let fd = descriptor(&mut e, name);
            let raw = construct(&mut e, 28, file, open, &[fd]).unwrap();
            assert!(locks.insert(reference(&e, raw, FILE, "closeLock", OBJ)));
            for slot in 28..=30 {
                let plain = construct(&mut e, slot, filter, wrap, &[raw]).unwrap();
                let standard = construct(&mut e, slot, buffered, sized, &[raw, 128]).unwrap();
                let nested = construct(&mut e, slot, buffered, default, &[plain]).unwrap();
                for (id, out, len) in [(plain, raw, 0), (standard, raw, 128), (nested, plain, 8192)]
                {
                    let instance = &e.java_instances.values[&id];
                    assert_eq!(instance.construction, Construction::Complete);
                    assert!(instance.constructed_owners.contains(FILTER));
                    assert!(instance.finalizer.is_none());
                    assert_eq!(reference(&e, id, FILTER, "out", OUTPUT), out);
                    assert_eq!(field(&e, id, FILTER, "closed", "Z"), Value::Boolean(false));
                    let lock = reference(&e, id, FILTER, "closeLock", OBJ);
                    assert_eq!(e.java_instances.values[&lock].class, "java/lang/Object");
                    assert!(locks.insert(lock));
                    if len != 0 {
                        assert_eq!(field(&e, id, BUFFERED, "count", "I"), Value::Int(0));
                        let buf = reference(&e, id, BUFFERED, "buf", "[B");
                        assert!(buffers.insert(buf));
                        assert_eq!(arrays::descriptor(&e, buf), Some("[B"));
                        assert_eq!(arrays::primitive_bytes(&e, buf).unwrap(), vec![0; len]);
                    }
                }
            }
        }
    }

    #[test]
    fn wrong_output_reference_types_fail_before_allocation_and_nonpositive_sizes_throw() {
        let mut e = Engine::new().unwrap();
        let (file, open) = ctor(&mut e, FILE, "(Ljava/io/FileDescriptor;)V");
        let (filter, wrap) = ctor(&mut e, FILTER, WRAP);
        let (buffered, default) = ctor(&mut e, BUFFERED, WRAP);
        let sized = lookup(&mut e, buffered, SIZED).unwrap();
        let fd = descriptor(&mut e, "err");
        let raw = construct(&mut e, 28, file, open, &[fd]).unwrap();
        for (slot, size) in [(28, 0_i32), (29, -1), (30, i32::MIN)] {
            assert!(construct(&mut e, slot, file, open, &[raw]).is_err());
            assert!(construct(&mut e, slot, filter, wrap, &[fd]).is_err());
            assert!(construct(&mut e, slot, buffered, default, &[fd]).is_err());
            assert!(construct(&mut e, slot, buffered, sized, &[fd, 128]).is_err());
            assert_eq!(jni::pending(&e), None);
            let arg = 0xdead_beef_0000_0000 | u64::from(size as u32);
            assert_eq!(
                construct(&mut e, slot, buffered, sized, &[raw, arg]).unwrap(),
                0
            );
            let exception = jni::pending(&e).unwrap();
            assert_eq!(
                e.java_instances.values[&exception].class,
                "java/lang/IllegalArgumentException"
            );
            jni::call(&mut e, 17).unwrap();
        }
        assert_eq!(field(&e, raw, FILE, "closed", "Z"), Value::Boolean(false));
    }

    #[test]
    fn null_filter_output_is_allowed_but_a_null_descriptor_keeps_the_failed_finalizable_receiver() {
        let mut e = Engine::new().unwrap();
        for owner in [FILTER, BUFFERED] {
            let (class, method) = ctor(&mut e, owner, WRAP);
            let wrapper = construct(&mut e, 30, class, method, &[0]).unwrap();
            assert_eq!(reference(&e, wrapper, FILTER, "out", OUTPUT), 0);
            assert_ne!(reference(&e, wrapper, FILTER, "closeLock", OBJ), 0);
        }
        let (file, open) = ctor(&mut e, FILE, "(Ljava/io/FileDescriptor;)V");
        assert_eq!(construct(&mut e, 28, file, open, &[0]).unwrap(), 0);
        let exception = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&exception].class,
            "java/lang/NullPointerException"
        );
        let (&id, object) = e
            .java_instances
            .values
            .iter()
            .find(|(_, v)| v.class == FILE)
            .unwrap();
        assert_eq!(object.construction, Construction::Failed);
        check_finalizer(&e, id);
        for (name, ty) in [
            ("closeLock", OBJ),
            ("guard", "Ldalvik/system/CloseGuard;"),
            ("tracker", "Llibcore/io/IoTracker;"),
        ] {
            assert_ne!(reference(&e, id, FILE, name, ty), 0);
        }
    }

    #[test]
    fn print_stream_defers_writers_and_checks_null_before_the_filter_constructor() {
        let mut e = Engine::new().unwrap();
        let print = "java/io/PrintStream";
        let (file, open) = ctor(&mut e, FILE, "(Ljava/io/FileDescriptor;)V");
        let (buffered, sized) = ctor(&mut e, BUFFERED, SIZED);
        let (class, plain) = ctor(&mut e, print, WRAP);
        let (_, auto) = ctor(&mut e, print, "(Ljava/io/OutputStream;Z)V");
        for name in ["out", "err"] {
            let fd = descriptor(&mut e, name);
            let raw = construct(&mut e, 28, file, open, &[fd]).unwrap();
            let stream = construct(&mut e, 28, buffered, sized, &[raw, 128]).unwrap();
            for slot in 28..=30 {
                for (method, args, flush) in [
                    (plain, vec![stream], false),
                    (auto, vec![stream, 1], true),
                    (auto, vec![stream, 0], false),
                ] {
                    let id = construct(&mut e, slot, class, method, &args).unwrap();
                    assert_eq!(reference(&e, id, FILTER, "out", OUTPUT), stream);
                    assert_ne!(reference(&e, id, FILTER, "closeLock", OBJ), 0);
                    assert_eq!(
                        field(&e, id, print, "autoFlush", "Z"),
                        Value::Boolean(flush)
                    );
                    for (field, ty) in [
                        ("charOut", "Ljava/io/OutputStreamWriter;"),
                        ("textOut", "Ljava/io/BufferedWriter;"),
                        ("charset", "Ljava/nio/charset/Charset;"),
                        ("formatter", "Ljava/util/Formatter;"),
                    ] {
                        assert_eq!(reference(&e, id, print, field, ty), 0);
                    }
                }
            }
            assert!(construct(&mut e, 28, class, auto, &[fd, 1]).is_err());
        }
        assert_eq!(construct(&mut e, 28, class, auto, &[0, 1]).unwrap(), 0);
        let exception = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&exception].class,
            "java/lang/NullPointerException"
        );
        let msg = reference(
            &e,
            exception,
            "java/lang/Throwable",
            "detailMessage",
            "Ljava/lang/String;",
        );
        assert_eq!(
            crate::strings::contents(&e, msg).unwrap(),
            "Null output stream"
                .encode_utf16()
                .collect::<Vec<_>>()
                .into()
        );
    }
}

#[test]
fn random_new_object_paths_match_seeded_engine() {
    let mut e = Engine::new().unwrap();
    let owner = "java/util/Random";
    let class = e.intern_class(owner).unwrap();
    let ctor = lookup(&mut e, class, "(J)V").unwrap();
    for slot in 28..=30 {
        let id = construct(&mut e, slot, class, ctor, &[123]).unwrap();
        let control = e.new_java_random(Some(123)).unwrap();
        assert_eq!(
            e.java_instances.values[&id].construction,
            crate::java::instances::Construction::Complete
        );
        for _ in 0..5 {
            assert_eq!(
                e.java_random_next_int(id).unwrap(),
                e.java_random_next_int(control).unwrap()
            );
        }
    }
}

#[test]
fn intent_filter_string_constructor_interns_action_or_throws_on_null() {
    use crate::java::values::Value;
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let owner = "android/content/IntentFilter";
    let class = e.intern_class(owner).unwrap();
    let method = lookup(&mut e, class, COPY).unwrap();
    assert_ne!(method, 0);
    let input = e.new_string("Aa").unwrap();
    let canonical = e.intern_utf16_string(&[65, 97]).unwrap();
    let receiver = construct(&mut e, 28, class, method, &[input]).unwrap();
    let fields = &e.java_instances.values[&receiver].fields;
    let Value::Reference(set) = fields[&(
        owner.into(),
        "mActions".into(),
        "Landroid/util/ArraySet;".into(),
    )] else {
        panic!()
    };
    let (storage, size) =
        crate::java::bootstrap::resource_collections::array_set::Storage::read(&e, set).unwrap();
    assert_eq!(size, 1);
    assert_eq!(
        arrays::get_reference(&e, storage.values, 0).unwrap(),
        canonical
    );
    assert_eq!(construct(&mut e, 28, class, method, &[0]).unwrap(), 0);
    assert_eq!(
        e.java_instances.values[&jni::pending(&e).unwrap()].class,
        "java/lang/NullPointerException"
    );
}

#[test]
fn cursor_index_error_accepts_signed_pair_and_explicit_message_in_all_jni_forms() {
    use crate::java::constructors::throwable;
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(throwable::CURSOR_BOUNDS).unwrap();
    let pair = lookup(&mut e, class, "(II)V").unwrap();
    let string = lookup(&mut e, class, COPY).unwrap();
    let text = e.new_string("bad cursor").unwrap();
    for slot in 28..=30 {
        let object = construct(&mut e, slot, class, pair, &[u64::MAX, 5]).unwrap();
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::CURSOR_BOUNDS
        );
        let message = throwable::message(&mut e, object).unwrap();
        assert_eq!(
            strings::contents(&e, message).unwrap().as_ref(),
            "Index -1 requested, with a size of 5"
                .encode_utf16()
                .collect::<Vec<_>>()
        );
        let object = construct(&mut e, slot, class, string, &[text]).unwrap();
        assert_eq!(throwable::message(&mut e, object).unwrap(), text);
        assert_eq!(jni::pending(&e), None);
    }
}
