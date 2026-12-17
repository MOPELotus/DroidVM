use super::*;
use crate::java::{classes, method_ids, values::Value, Key};
fn call(e: &mut Engine, name: &str, desc: &str, id: u64, flags: i32) -> u64 {
    invoke(
        e,
        name,
        desc,
        &[Register::Reference(id), Register::Word(flags as u32)],
    )
    .unwrap()
}
#[test]
fn rfc_vectors_all_public_conversions() {
    let mut e = Engine::new().unwrap();
    for (plain, encoded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        let bytes = e.new_byte_array(plain.as_bytes()).unwrap();
        let out = call(&mut e, "encode", "([BI)[B", bytes, 2);
        assert_eq!(
            arrays::primitive_bytes(&e, out).unwrap(),
            encoded.as_bytes()
        );
        let out = call(
            &mut e,
            "encodeToString",
            "([BI)Ljava/lang/String;",
            bytes,
            2,
        );
        assert_eq!(
            &*strings::contents(&e, out).unwrap(),
            encoded.encode_utf16().collect::<Vec<_>>()
        );
        let text = e.new_string(encoded).unwrap();
        let data = e.new_byte_array(encoded.as_bytes()).unwrap();
        for (id, desc) in [(text, "(Ljava/lang/String;I)[B"), (data, "([BI)[B")] {
            let out = call(&mut e, "decode", desc, id, 0);
            assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), plain.as_bytes());
        }
    }
}
#[test]
fn android_flags_and_unknown_bits() {
    for (flag, want) in [
        (0, "Zg==\n"),
        (1, "Zg\n"),
        (2, "Zg=="),
        (3, "Zg"),
        (4, "Zg==\r\n"),
        (6, "Zg=="),
    ] {
        assert_eq!(encode(b"f", flag), want.as_bytes());
        assert_eq!(encode(b"f", flag | 0x4000), want.as_bytes());
    }
    assert_eq!(encode(b"", 0), b"");
    assert_eq!(encode(b"foo", 0), b"Zm9v\n");
    for (flag, want) in [(2, "+/8="), (8, "-_8=\n"), (10, "-_8="), (11, "-_8")] {
        assert_eq!(encode(&[251, 255], flag), want.as_bytes());
        assert_eq!(decode(want.as_bytes(), flag).unwrap(), [251, 255]);
    }
}
#[test]
fn line_boundaries() {
    for n in [55, 56, 57, 58, 113, 114, 115] {
        let input = vec![b'a'; n];
        let out = encode(&input, 0);
        let lines = out.split(|&b| b == b'\n').collect::<Vec<_>>();
        assert_eq!(lines.len() - 1, n.div_ceil(57));
        assert!(lines.last().unwrap().is_empty());
        for line in &lines[..lines.len() - 2] {
            assert_eq!(line.len(), 76);
        }
        assert_eq!(decode(&out, 0).unwrap(), input);
    }
}
#[test]
fn lenient_decoder_and_padding() {
    for text in [
        "",
        "Zg==",
        "Zg",
        "Zm8=",
        "Zm8",
        "Zm9v",
        "Z g = =",
        "Z!g==",
        "\r\nZm9v\r\n",
        "!!!",
    ] {
        for flags in [0, 1, 2, 4, 7, 1024] {
            assert!(decode(text.as_bytes(), flags).is_some(), "{text}");
        }
    }
    let mut e = Engine::new().unwrap();
    for text in ["A", "=", "==", "Zg=", "Zg===", "=Zg=", "Zg==A", "Zm8=="] {
        let id = e.new_string(text).unwrap();
        let Err(Error::UncaughtJavaException { object }) = invoke(
            &mut e,
            "decode",
            "(Ljava/lang/String;I)[B",
            &[Register::Reference(id), Register::Word(0)],
        ) else {
            panic!("{text}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        let rendered = throwable::render(&mut e, object, String::new()).unwrap();
        assert!(rendered.contains("bad base-64"));
    }
}
#[test]
fn declarations_constants_and_method_ids() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, OWNER, 1).unwrap();
    for (n, v) in [
        ("DEFAULT", 0),
        ("NO_PADDING", 1),
        ("NO_WRAP", 2),
        ("CRLF", 4),
        ("URL_SAFE", 8),
        ("NO_CLOSE", 16),
    ] {
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&(n.into(), "I".into())],
            Value::Int(v)
        );
    }
    for (name, descriptor) in METHODS {
        assert!(declared(&e, OWNER, name, descriptor).unwrap());
        assert!(method_ids::discover(
            &mut e,
            &Key {
                class: OWNER.into(),
                name: name.into(),
                descriptor: descriptor.into(),
                is_static: true
            }
        )
        .unwrap());
    }
    for (name, desc) in [("encode", "([B)[B"), ("<init>", "()V"), ("<clinit>", "()V")] {
        assert!(!declared(&e, OWNER, name, desc).unwrap());
    }
    assert!(!declared(&e, "android/util/Base64$Encoder", "encode", "([BI)[B").unwrap());
}
#[test]
fn slices_and_failures() {
    let mut e = Engine::new().unwrap();
    for (name, input, expected) in [
        ("encode", &b"xxfoobaryy"[..], &b"Zm9vYmFy"[..]),
        ("decode", &b"xxZm9vYmFyyy"[..], &b"foobar"[..]),
    ] {
        let id = e.new_byte_array(input).unwrap();
        let len = if name == "encode" { 6 } else { 8 };
        let desc = "([BIII)[B";
        let out = invoke(
            &mut e,
            name,
            desc,
            &[
                Register::Reference(id),
                Register::Word(2),
                Register::Word(len),
                Register::Word(2),
            ],
        )
        .unwrap();
        assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), expected);
        for (offset, len) in [(-1, 3), (0, 100), (i32::MAX, 10)] {
            assert!(invoke(
                &mut e,
                name,
                desc,
                &[
                    Register::Reference(id),
                    Register::Word(offset as u32),
                    Register::Word(len as u32),
                    Register::Word(0)
                ]
            )
            .is_err());
        }
    }
    for name in ["encode", "decode"] {
        assert!(matches!(
            invoke(
                &mut e,
                name,
                "([BI)[B",
                &[Register::Reference(0), Register::Word(0)]
            ),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
    let id = e.new_string("wrong").unwrap();
    assert!(matches!(
        invoke(
            &mut e,
            "encode",
            "([BI)[B",
            &[Register::Reference(id), Register::Word(0)]
        ),
        Err(Error::InvalidJavaObject(_))
    ));
}

#[test]
fn negative_lengths_preserve_allocation_order() {
    let mut e = Engine::new().unwrap();
    let id = e.new_byte_array(b"abc").unwrap();
    for name in ["encode", "decode"] {
        let Err(Error::UncaughtJavaException { object }) = invoke(
            &mut e,
            name,
            "([BIII)[B",
            &[
                Register::Reference(id),
                Register::Word(0),
                Register::Word((-4i32) as u32),
                Register::Word(0),
            ],
        ) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NegativeArraySizeException"
        );
        let out = invoke(
            &mut e,
            name,
            "([BIII)[B",
            &[
                Register::Reference(id),
                Register::Word(0),
                Register::Word(u32::MAX),
                Register::Word(0),
            ],
        )
        .unwrap();
        assert!(arrays::primitive_bytes(&e, out).unwrap().is_empty());
    }
}

// JDK encoders have no wrapping; Android flags 2/10 select that shared subset.
#[test]
fn jdk21_standard_and_url_safe_encoding_vectors() {
    let mut e = Engine::new().unwrap();
    let input = e.new_byte_array(&[]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"");
    let input = e.new_byte_array(&[102]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zg==");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zg==");
    let input = e.new_byte_array(&[102, 111]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm8=");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm8=");
    let input = e.new_byte_array(&[102, 111, 111]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9v");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9v");
    let input = e.new_byte_array(&[102, 111, 111, 98]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYg==");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYg==");
    let input = e.new_byte_array(&[102, 111, 111, 98, 97]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYmE=");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYmE=");
    let input = e.new_byte_array(&[102, 111, 111, 98, 97, 114]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYmFy");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"Zm9vYmFy");
    let input = e.new_byte_array(&[251, 255, 239]).unwrap();
    let out = call(&mut e, "encode", "([BI)[B", input, 2);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"+//v");
    let out = call(&mut e, "encode", "([BI)[B", input, 10);
    assert_eq!(arrays::primitive_bytes(&e, out).unwrap(), b"-__v");
}
