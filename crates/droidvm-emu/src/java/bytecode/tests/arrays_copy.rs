//! Exercise both `Arrays.copyOf` overloads through DEX and guest JNI.
use super::super::file_jni_tests::call;
use super::*;
use crate::java::{arrays, source::Source, tests::minimal_dex};
use crate::{jni, Engine};

const OWNER: &str = "java/util/Arrays";
const OBJECTS: &str = "[Ljava/lang/Object;";
const STRINGS: &str = "[Ljava/lang/String;";
const SAME: &str = "([Ljava/lang/Object;I)[Ljava/lang/Object;";
const TYPED: &str = "([Ljava/lang/Object;ILjava/lang/Class;)[Ljava/lang/Object;";

fn lookup(e: &mut Engine, class: u64, desc: &str) -> u64 {
    let [name, sig] = ["copyOf", desc].map(|s| {
        let text = format!("{s}\0");
        let ptr = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(ptr, text.as_bytes()).unwrap();
        ptr
    });
    let id = call(e, 113, &[class, name, sig]);
    assert_ne!(id, 0);
    assert_eq!(call(e, 113, &[class, name, sig]), id);
    id
}

#[test]
fn jni_copy_of_extends_strings_and_reports_negative_lengths() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let id = lookup(&mut e, class, SAME);
    let src = arrays::allocate(&mut e, OWNER, STRINGS, 1).unwrap();
    let item = e.new_string("original").unwrap();
    arrays::put_reference(&mut e, src, 0, item).unwrap();
    let handle = call(&mut e, 114, &[class, id, src, 3]);
    let out = jni::resolve_reference(&e, handle).unwrap();
    assert_eq!(arrays::descriptor(&e, out), Some(STRINGS));
    assert_eq!(arrays::length(&e, out).unwrap(), 3);
    arrays::put_reference(&mut e, src, 0, 0).unwrap();
    assert_eq!(arrays::get_reference(&e, out, 0).unwrap(), item);
    assert_eq!(arrays::get_reference(&e, out, 2).unwrap(), 0);
    assert_eq!(call(&mut e, 114, &[class, id, src, u64::MAX]), 0);
    let ex = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&ex].class,
        "java/lang/NegativeArraySizeException"
    );
}

#[test]
fn jni_typed_copy_of_checks_only_the_copied_prefix() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let id = lookup(&mut e, class, TYPED);
    let src = arrays::allocate(&mut e, OWNER, OBJECTS, 2).unwrap();
    let item = e.new_string("ok").unwrap();
    arrays::put_reference(&mut e, src, 0, item).unwrap();
    arrays::put_reference(&mut e, src, 1, class).unwrap();
    let target = e.intern_class(STRINGS).unwrap();
    let args = e.alloc_data(24, 8).unwrap();
    for (i, v) in [src, 1, target].into_iter().enumerate() {
        e.write_u64(args + i as u64 * 8, v).unwrap();
    }
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    for (slot, ptr) in [(115, list), (116, args)] {
        let handle = call(&mut e, slot, &[class, id, ptr]);
        let out = jni::resolve_reference(&e, handle).unwrap();
        assert_eq!(arrays::descriptor(&e, out), Some(STRINGS));
        assert_eq!(arrays::length(&e, out).unwrap(), 1);
        assert_eq!(arrays::get_reference(&e, out, 0).unwrap(), item);
    }
    assert_eq!(call(&mut e, 114, &[class, id, src, 2, target]), 0);
    let ex = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&ex].class,
        "java/lang/ArrayStoreException"
    );
}

// Two external method IDs, with the shared return type also used as argument 0.
fn dex_source() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(216);
    dex[56..].fill(0);
    for (table, count, offset) in [(0, 7u32, 112u32), (1, 4, 140), (2, 2, 156), (4, 2, 180)] {
        let pos = 56 + table * 8;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in [
        "I",
        "LLI",
        "LLIL",
        "Ljava/lang/Class;",
        "Ljava/util/Arrays;",
        OBJECTS,
        "copyOf",
    ]
    .into_iter()
    .enumerate()
    {
        let addr = dex.len() as u32;
        dex[112 + i * 4..116 + i * 4].copy_from_slice(&addr.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    // Type IDs, both prototypes, method IDs, then the parameter lists.
    for (slot, value) in dex[140..216].chunks_exact_mut(4).zip([
        0u32, 3, 4, 5, 1, 3, 196, 2, 3, 204, 2, 6, 0x10002, 6, 2, 3, 3, 3, 1,
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("copy.dex".into(), dex).unwrap()
}

#[test]
fn dex_invoke_static_and_range_preserve_or_replace_component_type() {
    let mut e = Engine::new().unwrap();
    let source = dex_source();
    let src = arrays::allocate(&mut e, OWNER, STRINGS, 1).unwrap();
    let item = e.new_string("same reference").unwrap();
    arrays::put_reference(&mut e, src, 0, item).unwrap();
    let target = e.intern_class(OBJECTS).unwrap();
    let args = [
        Register::Reference(src),
        Register::Word(2),
        Register::Reference(target),
    ];
    for (desc, count, invoke, index, regs, expected) in [
        (SAME, 2, 0x2071, 0, 0x10, STRINGS),
        (TYPED, 3, 0x0377, 1, 0, OBJECTS),
    ] {
        let mut m = ordinary(desc, count, count, &[invoke, index, regs, 0x000c, 0x0011]);
        m.code.as_mut().unwrap().outgoing = count;
        let Returned::Reference(out) = execute_static(
            "java/lang/Object",
            &m,
            Some(&source),
            &args[..usize::from(count)],
            Some(&mut e),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(arrays::descriptor(&e, out), Some(expected));
        assert_ne!(src, out);
        assert_eq!(arrays::get_reference(&e, out, 0).unwrap(), item);
        assert_eq!(arrays::get_reference(&e, out, 1).unwrap(), 0);

        // The short form reads source.getClass() before allocation, whereas
        // the typed form checks the length of the new array first.
        let invalid = [
            Register::Reference(0),
            Register::Word(u32::MAX),
            Register::Reference(target),
        ];
        let outcome = execute_static(
            "java/lang/Object",
            &m,
            Some(&source),
            &invalid[..usize::from(count)],
            Some(&mut e),
        );
        let Err(Error::UncaughtJavaException { object }) = outcome else {
            panic!("expected a guest exception for {desc}, got {outcome:?}")
        };
        let expected_exception = if desc == SAME {
            "java/lang/NullPointerException"
        } else {
            "java/lang/NegativeArraySizeException"
        };
        assert_eq!(e.java_instances.values[&object].class, expected_exception);
    }
}

#[test]
fn lookup_rejects_instance_ids_and_unmodeled_primitive_overloads() {
    use crate::java::{method_ids, Key};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    for (descriptor, is_static) in [(SAME, false), (TYPED, false), ("([II)[I", true)] {
        let key = Key {
            class: OWNER.into(),
            name: "copyOf".into(),
            descriptor: descriptor.into(),
            is_static,
        };
        assert!(!method_ids::discover(&mut e, &key).unwrap());
        assert!(!e.java_methods.ids.contains_key(&key));
    }
}

#[test]
fn jni_system_arraycopy_moves_overlapping_bytes_and_raises_on_bad_range() {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    let class = e.intern_class("java/lang/System").unwrap();
    let [name, sig] = ["arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V"].map(|s| {
        let addr = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
        e.write(addr, format!("{s}\0").as_bytes()).unwrap();
        addr
    });
    let method = call(&mut e, 113, &[class, name, sig]);
    assert_ne!(method, 0);
    let array = e.new_byte_array(&[1, 2, 3, 4]).unwrap();
    call(&mut e, 141, &[class, method, array, 0, array, 1, 3]);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(arrays::primitive_bytes(&e, array).unwrap(), [1, 1, 2, 3]);
    call(&mut e, 141, &[class, method, array, 0, array, 1, 4]);
    let ex = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&ex].class,
        "java/lang/ArrayIndexOutOfBoundsException"
    );
}
