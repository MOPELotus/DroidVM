//! A synthetic caller references the bootstrap `File` class without defining it.
use super::*;
use crate::java::{classes::State, instances::Construction, source::Source, tests::minimal_dex};
use crate::{strings, Engine};
use droidvm_apk::dex::{ExceptionTable, Handler, TryRange};

fn caller() -> Source {
    let mut bytes = minimal_dex();
    bytes.truncate(212);
    bytes[56..].fill(0);
    for (slot, value) in bytes[56..96].chunks_exact_mut(4).zip([
        8_u32, 112, // strings
        3, 144, // types
        2, 156, // prototypes
        0, 0, // fields
        3, 180, // methods
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (index, text) in [
        "<init>",
        "L",
        "Ljava/io/File;",
        "Ljava/lang/String;",
        "V",
        "VL",
        "getAbsolutePath",
        "getPath",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = bytes.len() as u32;
        bytes[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
    }
    for (slot, value) in bytes[144..212].chunks_exact_mut(4).zip([
        2_u32,
        3,
        4, // File, String, void
        1,
        1,
        0, // ()Ljava/lang/String;
        5,
        2,
        204, // (Ljava/lang/String;)V
        0x0001_0000,
        0, // method@0: File.<init>
        0,
        6, // method@1: File.getAbsolutePath
        0,
        7, // method@2: File.getPath
        1,
        1, // type_list: one String argument, then padding
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    let len = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("files.dex".into(), bytes).unwrap()
}

fn engine() -> Engine {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    e
}

fn getter(index: u16, range: bool) -> Method {
    // The incoming String immediately follows the new receiver in the
    // register file. Range form places both beyond the packed register limit.
    let (receiver, direct, arguments, virtual_call) = if range {
        (16, 0x0276, 16, 0x0174)
    } else {
        (0, 0x2070, 0x0010, 0x106e)
    };
    let mut m = ordinary(
        "(Ljava/lang/String;)Ljava/lang/String;",
        receiver + 2,
        1,
        &[
            0x22 | receiver << 8,
            0, // new-instance File
            direct,
            0,
            arguments, // invoke-direct {file, pathname}
            virtual_call,
            index,
            receiver,
            0x000c,
            0x0011, // move-result-object v0; return-object v0
        ],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    m
}

#[test]
fn packed_and_range_calls_construct_files_and_return_java_paths() {
    let source = caller();
    for range in [false, true] {
        let mut e = engine();
        for (input, path, absolute) in [
            ("a//b/", "a/b", "/guest/a/b"),
            ("/a/../b", "/a/../b", "/a/../b"),
            ("", "", "/guest"),
        ] {
            let original = e.new_string(input).unwrap();
            for (index, expected) in [(2, path), (1, absolute)] {
                let result = execute_static(
                    "Example",
                    &getter(index, range),
                    Some(&source),
                    &[Register::Reference(original)],
                    Some(&mut e),
                )
                .unwrap();
                let Returned::Reference(id) = result else {
                    panic!("expected a path string")
                };
                assert_eq!(
                    strings::contents(&e, id).unwrap().as_ref(),
                    expected.encode_utf16().collect::<Vec<_>>()
                );
                if input == expected {
                    assert_eq!(id, original);
                }
            }
        }
        assert_eq!(
            e.java_methods.classes["java/io/File"].state,
            State::Initialized
        );
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(crate::jni::pending(&e), None);
    }
}

#[test]
fn null_filename_is_caught_at_the_direct_invoke_and_never_publishes_a_file() {
    let source = caller();
    for (direct, args) in [(0x2070, 0x0010), (0x0276, 0)] {
        let mut e = engine();
        let mut m = ordinary(
            "()Ljava/lang/NullPointerException;",
            2,
            0,
            &[
                0x0022, 0, 0x0112, // new-instance v0, File; const/4 v1, #0
                direct, 0, args, // only this instruction is covered
                0x0012, 0x0011, // normal path returns null
                0x000d, 0x0011, // handler returns the exception
            ],
        );
        let code = m.code.as_mut().unwrap();
        code.outgoing = 2;
        code.tries = 1;
        code.exceptions = Some(ExceptionTable {
            ranges: vec![TryRange {
                start: 3,
                end: 6,
                handler: 0,
            }],
            handlers: vec![Handler {
                typed: vec![("Ljava/lang/NullPointerException;".into(), 8)],
                catch_all: None,
            }],
        });
        let result =
            execute_static("java/lang/Object", &m, Some(&source), &[], Some(&mut e)).unwrap();
        let Returned::Reference(id) = result else {
            panic!("expected caught exception")
        };
        assert_ne!(id, 0);
        assert_eq!(
            e.java_instances.values[&id].class,
            "java/lang/NullPointerException"
        );
        let mut files = e
            .java_instances
            .values
            .values()
            .filter(|i| i.class == "java/io/File");
        assert_eq!(files.next().unwrap().construction, Construction::Failed);
        assert!(files.next().is_none());
        assert_eq!(crate::jni::pending(&e), None);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}
