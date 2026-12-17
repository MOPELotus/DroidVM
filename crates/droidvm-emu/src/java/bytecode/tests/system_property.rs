//! Both `System.getProperty` overloads resolved from a synthetic DEX.
use super::*;
use crate::java::{
    bootstrap::concurrent_map::tests::fixture, classes::State, source::Source, tests::minimal_dex,
    values::Value,
};
use crate::{java_properties::fixture_plan, strings, Engine};

const STRING: &str = "Ljava/lang/String;";
const SYSTEM: &str = "java/lang/System";

fn caller() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(196);
    dex[56..].fill(0);
    for (slot, word) in dex[56..96].chunks_exact_mut(4).zip([
        5u32, 112, // strings
        2, 132, // types
        2, 140, // prototypes
        0, 0, // fields
        2, 164, // methods
    ]) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    for (index, text) in ["LL", "LLL", STRING, "Ljava/lang/System;", "getProperty"]
        .into_iter()
        .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + 4 * index..116 + 4 * index].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    for (slot, word) in dex[132..196].chunks_exact_mut(4).zip([
        2u32,
        3, // type 0 = String, type 1 = System
        0,
        0,
        180, // (String)String
        1,
        0,
        188, // (String,String)String
        1,
        4, // method 0
        0x0001_0001,
        4, // method 1
        1,
        0, // one String and padding
        2,
        0, // two Strings
    ]) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    let len = dex.len() as u32;
    dex[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("system-property.dex".into(), dex).unwrap()
}

fn engine() -> Engine {
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_java_properties(fixture_plan(&[])).unwrap();
    e
}

fn get(
    e: &mut Engine,
    source: &Source,
    key: u64,
    default: Option<u64>,
    range: bool,
) -> Result<u64, Error> {
    let index = u16::from(default.is_some());
    let count = index + 1;
    // Use incoming v1 (and v2) for 35c, or v16 (and v17) for 3rc.
    let (first, opcode, operands) = if range {
        (16, 0x77 | (count << 8), 16)
    } else {
        (1, 0x71 | (count << 12), if count == 2 { 0x21 } else { 1 })
    };
    let desc = if default.is_some() {
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
    } else {
        "(Ljava/lang/String;)Ljava/lang/String;"
    };
    let mut m = ordinary(
        desc,
        first + count,
        count,
        &[opcode, index, operands, 0x000c, 0x0011],
    );
    m.code.as_mut().unwrap().outgoing = count;
    let args = [
        Register::Reference(key),
        Register::Reference(default.unwrap_or(0)),
    ];
    let result = execute_static(
        // Exception stack traces require a declared caller mirror.
        "dalvik/system/DexPathList",
        &m,
        Some(source),
        &args[..usize::from(count)],
        Some(e),
    );
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(crate::jni::pending(e), None);
    let Returned::Reference(value) = result? else {
        panic!("expected a property reference");
    };
    Ok(value)
}

#[test]
fn both_static_forms_preserve_property_and_fallback_identity() {
    let mut e = engine();
    let source = caller();
    let fallback = e.new_utf16_string(&[0xd800, 0, 0x61]).unwrap();
    let missing = e.new_string("sample.missing").unwrap();
    assert_eq!(e.java_methods.classes[SYSTEM].state, State::Uninitialized);
    for range in [false, true] {
        for (name, expected) in [("java.library.path", "/lib"), ("user.home", "")] {
            let key = e.new_string(name).unwrap();
            let found = get(&mut e, &source, key, None, range).unwrap();
            assert_eq!(e.java_methods.classes[SYSTEM].state, State::Initialized);
            assert_eq!(
                strings::contents(&e, found).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
            assert_eq!(
                get(&mut e, &source, key, Some(fallback), range).unwrap(),
                found
            );
        }
        for default in [Some(fallback), None, Some(0)] {
            assert_eq!(
                get(&mut e, &source, missing, default, range).unwrap(),
                default.unwrap_or(0)
            );
        }
    }
}

#[test]
fn invalid_keys_throw_even_with_a_default() {
    let mut e = engine();
    let source = caller();
    let fallback = e.new_string("fallback").unwrap();
    let empty = e.new_string("").unwrap();
    let detail = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        STRING.into(),
    );
    for (key, class, message) in [
        (0, "java/lang/NullPointerException", "key can't be null"),
        (
            empty,
            "java/lang/IllegalArgumentException",
            "key can't be empty",
        ),
    ] {
        for range in [false, true] {
            for default in [None, Some(fallback)] {
                let result = get(&mut e, &source, key, default, range);
                let Err(Error::UncaughtJavaException { object }) = result else {
                    panic!("expected {class}, got {result:?}");
                };
                let thrown = &e.java_instances.values[&object];
                assert_eq!(thrown.class, class);
                let Value::Reference(id) = thrown.fields[&detail] else {
                    panic!("missing exception message");
                };
                assert_eq!(
                    strings::contents(&e, id).unwrap().as_ref(),
                    message.encode_utf16().collect::<Vec<_>>()
                );
            }
        }
    }
}
