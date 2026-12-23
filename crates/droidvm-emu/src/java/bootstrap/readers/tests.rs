use super::*;
use crate::java::{classes, constructors, instances};
use droidvm_apk::dex::MemberReference;

fn construct(e: &mut Engine, owner: &str, sig: &str, arg: u64) -> Result<u64, Error> {
    let ty = format!("L{owner};");
    let receiver = instances::allocate(e, owner, &ty)?;
    let method = MemberReference {
        owner: ty,
        name: "<init>".into(),
        descriptor: sig.into(),
    };
    assert!(constructors::invoke_argument(
        e,
        &method,
        receiver,
        Some(Value::Reference(arg))
    )?);
    Ok(receiver)
}

fn wrap(e: &mut Engine, file: u64) -> (u64, u64) {
    let input = construct(e, INPUT, "(Ljava/io/InputStream;)V", file).unwrap();
    let buffered = construct(e, BUFFERED, "(Ljava/io/Reader;)V", input).unwrap();
    (input, buffered)
}

#[test]
fn readers_keep_their_locks_and_initialize_distinct_buffers() {
    let mut e = Engine::new().unwrap();
    let fd = "java/io/FileDescriptor";
    classes::initialize_engine(&mut e, fd, 1).unwrap();
    let Value::Reference(stdin) =
        e.java_methods.classes[fd].fields[&("in".into(), "Ljava/io/FileDescriptor;".into())]
    else {
        panic!()
    };
    let file = construct(&mut e, FILE, "(Ljava/io/FileDescriptor;)V", stdin).unwrap();
    let (input, buffered) = wrap(&mut e, file);
    let decoder = &e.java_methods.decoders[&input];
    assert_eq!(arrays::length(&e, decoder.bytes).unwrap(), 8192);
    assert!(!decoder.closed);
    assert_eq!(decoder.carried, 0);
    let chars = reference(&e, buffered, BUFFERED, "cb", "[C").unwrap();
    assert_eq!(arrays::length(&e, chars).unwrap(), 8192);
    for (id, lock) in [(input, file), (buffered, input)] {
        assert_eq!(
            reference(&e, id, READER, "lock", "Ljava/lang/Object;").unwrap(),
            lock
        );
        assert!(e.java_instances.values[&id]
            .constructed_owners
            .contains(READER));
    }
    let (other_input, other) = wrap(&mut e, file);
    assert_ne!(
        e.java_methods.decoders[&input].bytes,
        e.java_methods.decoders[&other_input].bytes
    );
    assert_ne!(chars, reference(&e, other, BUFFERED, "cb", "[C").unwrap());
}

#[test]
fn null_locks_and_unsupported_dependencies_fail_before_publication() {
    let mut e = Engine::new().unwrap();
    for (name, sig) in [
        (FILE_READER, "(Ljava/lang/String;)V"),
        (FILE_READER, "(Ljava/io/File;)V"),
        (INPUT, "(Ljava/io/InputStream;)V"),
        (BUFFERED, "(Ljava/io/Reader;)V"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = construct(&mut e, name, sig, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        assert!(e
            .java_instances
            .values
            .values()
            .any(|v| v.class == name && v.construction == Construction::Failed));
    }
    let s = e.new_string("not an input").unwrap();
    assert!(construct(&mut e, INPUT, "(Ljava/io/InputStream;)V", s).is_err());
    assert!(e.java_methods.decoders.is_empty());
}

fn opened(data: &[u8]) -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e.configure_java_file_properties("/", Some("/runtime"), None, None)
        .unwrap();
    e.mount_read_only(b"/guest", [(b"text".to_vec(), std::sync::Arc::from(data))])
        .unwrap();
    let path = e.new_string("/guest/text").unwrap();
    let file = construct(&mut e, FILE, "(Ljava/lang/String;)V", path).unwrap();
    let (input, buffered) = wrap(&mut e, file);
    (e, input, buffered)
}

fn line(e: &mut Engine, id: u64) -> Result<Option<String>, Error> {
    let method = MemberReference {
        owner: format!("L{BUFFERED};"),
        name: "readLine".into(),
        descriptor: "()Ljava/lang/String;".into(),
    };
    let Some(Returned::Reference(value)) = invoke(e, BUFFERED, &method, id, 0x6e, &[])? else {
        panic!()
    };
    Ok(if value == 0 {
        None
    } else {
        Some(String::from_utf16(&crate::strings::contents(e, value)?).unwrap())
    })
}

#[test]
fn cr_lf_split_empty_lines_and_unterminated_tail() {
    let long = "X".repeat(8191);
    let data = format!("{long}\r\n\r\r\n\n文\u{0}末");
    let (mut e, _, id) = opened(data.as_bytes());
    for expected in [&long[..], "", "", "", "文\u{0}末"] {
        assert_eq!(line(&mut e, id).unwrap().as_deref(), Some(expected));
    }
    for _ in 0..2 {
        assert_eq!(line(&mut e, id).unwrap(), None);
    }
}

#[test]
fn utf8_crosses_buffers_and_replaces_truncated_eof() {
    for (symbol, suffix) in [
        ("é", 1),
        ("文", 1),
        ("文", 2),
        ("😀", 1),
        ("😀", 2),
        ("😀", 3),
    ] {
        let long = format!("{}{symbol}\u{feff}", "a".repeat(8192 - suffix));
        let mut data = long.as_bytes().to_vec();
        data.extend([0x0a, 0xff, 0xe2, 0x82, 0x21, 0xf0, 0x9f]);
        let (mut e, _, id) = opened(&data);
        assert_eq!(line(&mut e, id).unwrap(), Some(long));
        assert_eq!(line(&mut e, id).unwrap().as_deref(), Some("��!�"));
        assert_eq!(line(&mut e, id).unwrap(), None);
    }
}

#[test]
fn close_dispatch_is_idempotent_and_closes_source() {
    let (mut e, input, id) = opened(b"one\ntwo\n");
    assert_eq!(line(&mut e, id).unwrap().as_deref(), Some("one"));
    for (owner, opcode) in [
        (AUTO, 0x72),
        (CLOSEABLE, 0x78),
        (READER, 0x74),
        (BUFFERED, 0x6e),
    ] {
        let close = MemberReference {
            owner: format!("L{owner};"),
            name: "close".into(),
            descriptor: "()V".into(),
        };
        assert_eq!(
            invoke(&mut e, BUFFERED, &close, id, opcode, &[]).unwrap(),
            Some(Returned::Void)
        );
    }
    assert!(e.java_methods.decoders[&input].closed);
    assert_eq!(reference(&e, id, BUFFERED, "cb", "[C").unwrap(), 0);
    let Err(Error::UncaughtJavaException { object }) = line(&mut e, id) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/io/IOException"
    );
}
