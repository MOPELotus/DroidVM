//! DEX calls to the bootstrap `StringBuilder` constructor, `append(String)` and `toString()`.
use super::*;
use crate::java::{source::Source, tests::minimal_dex};
use crate::{strings, Engine};

fn caller(with_string: bool) -> Source {
    let mut dex = minimal_dex();
    dex.truncate(224);
    dex[56..].fill(0);
    // The caller only imports these methods. It defines no boot classes.
    for (slot, value) in dex[56..96].chunks_exact_mut(4).zip([
        8_u32, 112, // strings
        3, 144, // types
        3, 156, // prototypes
        0, 0, // fields
        3, 192, // methods
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "L",
        "LL",
        "Ljava/lang/String;",
        "Ljava/lang/StringBuilder;",
        "V",
        "append",
        "toString",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + i * 4..116 + i * 4].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    for (slot, value) in dex[144..224].chunks_exact_mut(4).zip([
        3_u32,
        4,
        5, // String, StringBuilder, void
        1,
        0,
        0, // ()String
        2,
        1,
        216, // (String)StringBuilder
        5,
        2,
        0, // ()V
        0x0002_0001,
        0, // method@0: StringBuilder.<init>
        0x0001_0001,
        6, // method@1: StringBuilder.append
        1,
        7, // method@2: StringBuilder.toString
        1,
        0, // type_list: one String argument and padding
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    if with_string {
        // Use a distinct shorty for (String)V and share the existing
        // one-String parameter type list with append.
        let off = dex.len() as u32;
        dex.extend_from_slice(b"\x02VL\0");
        let table = dex.len().next_multiple_of(4);
        dex.resize(table, 0);
        dex.extend_from_within(112..144);
        dex.extend_from_slice(&off.to_le_bytes());
        dex[56..60].copy_from_slice(&9_u32.to_le_bytes());
        dex[60..64].copy_from_slice(&(table as u32).to_le_bytes());
        dex[180..184].copy_from_slice(&8_u32.to_le_bytes());
        dex[188..192].copy_from_slice(&216_u32.to_le_bytes());
    }
    let len = dex.len() as u32;
    dex[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("builder.dex".into(), dex).unwrap()
}

fn concatenate(range: bool) -> Method {
    // Packed calls ignore both append results and use the original receiver.
    // Range calls chain the second append through the first result in v17.
    // Both forms finally call toString() on the original builder.
    let (receiver, direct, append, first, second, stringify) = if range {
        (16, 0x0176, 0x0274, 16, 17, 0x0174)
    } else {
        (1, 0x1070, 0x206e, 0x21, 0x31, 0x106e)
    };
    let mut units = vec![
        0x22 | receiver << 8,
        1, // new-instance StringBuilder
        direct,
        0,
        receiver,
        append,
        1,
        first,
    ];
    if range {
        units.push(0x110c); // move-result-object v17
    }
    units.extend_from_slice(&[
        append, 1, second, stringify, 2, receiver, 0x000c,
        0x0011, // move-result-object v0, return-object v0
    ]);
    let mut m = ordinary(
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        receiver + 3,
        2,
        &units,
    );
    m.code.as_mut().unwrap().outgoing = 2;
    m
}

#[test]
fn packed_and_range_builder_calls_append_utf16_and_spell_out_null() {
    let source = caller(false);
    let mut e = Engine::new().unwrap();
    let text = e.new_string("中🙂").unwrap();
    for range in [false, true] {
        let method = concatenate(range);
        for (left, right, expected) in [(text, 0, "中🙂null"), (0, text, "null中🙂")] {
            let result = execute_static(
                "Example",
                &method,
                Some(&source),
                &[Register::Reference(left), Register::Reference(right)],
                Some(&mut e),
            )
            .unwrap();
            let Returned::Reference(id) = result else {
                panic!("expected StringBuilder.toString() to return a String")
            };
            assert_eq!(
                strings::contents(&e, id).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
            assert_eq!(e.java_methods.frames, Vec::new());
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(crate::jni::pending(&e), None);
        }
    }
}

#[test]
fn constructor_copies_initial_string_and_append_uses_remaining_capacity() {
    let source = caller(true);
    let mut e = Engine::new().unwrap();
    let left = e.new_string("pref/").unwrap();
    let right = e.new_string("路径").unwrap();
    // v1 is the builder, v2 and v3 are incoming strings.
    let mut method = ordinary(
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        4,
        2,
        &[
            0x0122, 1, 0x2070, 0, 0x21, 0x206e, 1, 0x31, 0x106e, 2, 1, 0x000c, 0x0011,
        ],
    );
    method.code.as_mut().unwrap().outgoing = 2;
    let call = |e: &mut Engine, s: u64| {
        execute_static(
            "java/lang/Object",
            &method,
            Some(&source),
            &[Register::Reference(s), Register::Reference(right)],
            Some(e),
        )
    };
    let Returned::Reference(id) = call(&mut e, left).unwrap() else {
        panic!()
    };
    assert_eq!(
        strings::contents(&e, id).unwrap().as_ref(),
        "pref/路径".encode_utf16().collect::<Vec<_>>()
    );
    let Err(Error::UncaughtJavaException { object }) = call(&mut e, 0) else {
        panic!("expected null constructor argument to throw")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
}
