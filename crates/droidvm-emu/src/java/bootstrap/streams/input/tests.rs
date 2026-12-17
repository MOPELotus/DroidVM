use super::super::GUARD;
use super::*;
use crate::java::{
    arrays,
    constructors::{self, throwable},
    instances,
};
use std::sync::Arc;

fn setup() -> Engine {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    e.configure_java_file_properties("/", Some("/runtime"), None, None)
        .unwrap();
    e.mount_read_only(
        b"/guest",
        [(b"sample".to_vec(), Arc::from(&b"abc\xFF"[..]))],
    )
    .unwrap();
    e
}
fn stream(e: &mut Engine, name: &str) -> Result<u64, Error> {
    let id = instances::allocate(e, FILE, "Ljava/io/FileInputStream;")?;
    let path = e.new_string(name)?;
    constructors::string_argument(e, FILE, id, path)?;
    Ok(id)
}
fn check_error(e: &Engine, err: &Error, expected: &str) -> u64 {
    let &Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.java_instances.values[&object].class, expected);
    object
}
fn text(e: &mut Engine, err: u64) -> String {
    let message = throwable::message(e, err).unwrap();
    String::from_utf16(&crate::strings::contents(e, message).unwrap()).unwrap()
}

#[test]
fn read_uses_shared_guest_offset_and_close_releases_only_owned_slot() {
    let mut e = setup();
    let id = stream(&mut e, "//guest//sample/").unwrap();
    let descriptor = reference(&e, id, "fd", FD).unwrap();
    let raw = fd::number(&mut e, descriptor).unwrap() as i32;
    assert_eq!(
        fd::owner(&mut e, descriptor).unwrap(),
        owner_tag(&mut e, id).unwrap()
    );
    let guard = reference(&e, id, "guard", GUARD_TYPE).unwrap();
    let Value::Reference(info) =
        field(&e, guard, GUARD, "closerNameOrAllocationInfo", OBJ).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        text(&mut e, info),
        "Explicit termination method 'close' not called"
    );
    let duplicate = e.descriptors.duplicate(raw).unwrap().unwrap();
    let bytes = e.new_byte_array(&[9; 5]).unwrap();
    let target = MemberReference {
        owner: "Ljava/io/InputStream;".into(),
        name: "read".into(),
        descriptor: "([BII)I".into(),
    };
    assert_eq!(
        invoke(
            &mut e,
            FILE,
            &target,
            id,
            &[
                Register::Reference(bytes),
                Register::Word(1),
                Register::Word(2)
            ]
        )
        .unwrap(),
        Some(Returned::Word(2))
    );
    assert_eq!(
        arrays::primitive_bytes(&e, bytes).unwrap(),
        &[9, 97, 98, 9, 9]
    );
    assert_eq!(e.descriptors.snapshot_position(duplicate), Some(2));
    assert_eq!(read(&mut e, id, bytes, 0, 5).unwrap(), 2);
    assert_eq!(
        arrays::primitive_bytes(&e, bytes).unwrap(),
        &[99, 255, 98, 9, 9]
    );
    assert_eq!(read(&mut e, id, bytes, 1, 3).unwrap(), -1);
    let target = MemberReference {
        owner: "Ljava/io/InputStream;".into(),
        name: "close".into(),
        descriptor: "()V".into(),
    };
    assert_eq!(
        invoke(&mut e, FILE, &target, id, &[]).unwrap(),
        Some(Returned::Void)
    );
    assert_eq!(
        field(&e, guard, GUARD, "closerNameOrAllocationInfo", OBJ).unwrap(),
        Value::Reference(0)
    );
    assert_eq!(fd::number(&mut e, descriptor).unwrap(), u32::MAX);
    assert_eq!(fd::owner(&mut e, descriptor).unwrap(), 0);
    assert!(e.descriptors.get(raw).is_none());
    assert_eq!(e.descriptors.snapshot_position(duplicate), Some(4));
    assert_eq!(e.descriptors.open_snapshot(0, vec![]).unwrap(), raw);
    close(&mut e, id).unwrap();
    assert!(e.descriptors.get(raw).is_some());
    assert_eq!(read(&mut e, id, bytes, 5, 0).unwrap(), 0);
    let err = read(&mut e, id, bytes, 0, 1).unwrap_err();
    let ex = check_error(&e, &err, "java/io/IOException");
    assert_eq!(text(&mut e, ex), "Stream Closed");
}

#[test]
fn unmodeled_paths_stay_distinct_from_guest_file_not_found() {
    let mut e = setup();
    assert!(matches!(
        stream(&mut e, "/unknown/file"),
        Err(Error::UnsupportedImport(_))
    ));
    e.declare_absent_paths([b"/absent".to_vec()]).unwrap();
    for (path, msg) in [
        ("/absent", "ENOENT"),
        ("/guest/missing", "ENOENT"),
        ("/guest", "EISDIR"),
        ("/guest/a\0b", "Invalid file path"),
    ] {
        let err = stream(&mut e, path).unwrap_err();
        let ex = check_error(&e, &err, "java/io/FileNotFoundException");
        assert!(text(&mut e, ex).contains(msg));
    }
    assert!(e.descriptors.get(3).is_none());
}

#[test]
fn borrowed_stream_closes_without_releasing_descriptor_and_bad_ranges_do_not_read() {
    let mut e = setup();
    let owner = stream(&mut e, "/guest/sample").unwrap();
    let descriptor = reference(&e, owner, "fd", FD).unwrap();
    let id = instances::allocate(&mut e, FILE, "Ljava/io/FileInputStream;").unwrap();
    let target = MemberReference {
        owner: "Ljava/io/FileInputStream;".into(),
        name: "<init>".into(),
        descriptor: "(Ljava/io/FileDescriptor;)V".into(),
    };
    assert!(
        constructors::invoke_argument(&mut e, &target, id, Some(Value::Reference(descriptor)))
            .unwrap()
    );
    let bytes = e.new_byte_array(&[0; 2]).unwrap();
    let err = read(&mut e, id, bytes, 2, 1).unwrap_err();
    check_error(&e, &err, "java/lang/ArrayIndexOutOfBoundsException");
    let err = read(&mut e, id, 0, 0, 0).unwrap_err();
    check_error(&e, &err, "java/lang/NullPointerException");
    assert_eq!(read(&mut e, id, bytes, 0, 1).unwrap(), 1);
    close(&mut e, id).unwrap();
    assert_eq!(read(&mut e, owner, bytes, 1, 1).unwrap(), 1);
    assert_eq!(arrays::primitive_bytes(&e, bytes).unwrap(), b"ab");
    let raw = fd::number(&mut e, descriptor).unwrap() as i32;
    assert!(e.descriptors.close(raw));
    assert_eq!(e.descriptors.open_snapshot(0, vec![99]).unwrap(), raw);
    assert!(read(&mut e, owner, bytes, 0, 1).is_err());
    assert!(close(&mut e, owner).is_err());
    assert_eq!(e.descriptors.snapshot_remaining(raw), Some([99].as_slice()));
}

#[test]
fn proc_version_requires_a_guest_binding_and_returns_its_exact_bytes() {
    let mut e = setup();
    assert!(matches!(
        stream(&mut e, "/proc/version"),
        Err(Error::UnsupportedImport(_))
    ));
    e.configure_proc_version("test guest banner").unwrap();
    let id = stream(&mut e, "/proc/version").unwrap();
    let bytes = e.new_byte_array(&[0; 64]).unwrap();
    assert_eq!(read(&mut e, id, bytes, 0, 64).unwrap(), 18);
    assert_eq!(
        &arrays::primitive_bytes(&e, bytes).unwrap()[..18],
        b"test guest banner\n"
    );
    assert_eq!(read(&mut e, id, bytes, 0, 64).unwrap(), -1);
    close(&mut e, id).unwrap();
    assert!(e.descriptors.get(3).is_none());
}
