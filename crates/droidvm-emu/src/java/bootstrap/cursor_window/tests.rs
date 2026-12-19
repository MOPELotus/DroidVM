use super::*;
use crate::java::{arrays, dex_file};

fn fixture(size: i32, columns: i32) -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = new(&mut e, 0, size).unwrap();
    assert!(set_num_columns(&mut e, id, columns).unwrap());
    (e, id)
}

fn string(e: &mut Engine, id: u64, row: i32, col: i32) -> String {
    let text = get_string(e, id, row, col).unwrap();
    String::from_utf16(&strings::contents(e, text).unwrap()).unwrap()
}

fn exception(e: &Engine, result: &Error, owner: &str) -> String {
    let Error::UncaughtJavaException { object } = result else {
        panic!("{result:?}")
    };
    let instance = &e.java_instances.values[object];
    assert_eq!(instance.class, owner);
    let Value::Reference(text) = instance.fields[&(
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        NAME.into(),
    )] else {
        panic!()
    };
    String::from_utf16(&strings::contents(e, text).unwrap()).unwrap()
}

#[test]
fn capacity_inflation_preserves_slots_and_variable_data() {
    let (mut e, id) = fixture(16_404, 1);
    assert!(alloc_row(&mut e, id).unwrap());
    assert!(put(&mut e, id, 0, 0, Column::Text(b"abc".to_vec())).unwrap());
    for _ in 1..1025 {
        assert!(alloc_row(&mut e, id).unwrap());
    }
    assert!(!alloc_row(&mut e, id).unwrap());
    assert!(put(&mut e, id, 1024, 0, Column::Integer(-1)).unwrap());
    assert_eq!(get_long(&mut e, id, 1024, 0).unwrap(), -1);
    assert_eq!(string(&mut e, id, 0, 0), "abc");
    assert_eq!(num_rows(&mut e, id).unwrap(), 1025);
    assert!(set_num_columns(&mut e, id, 1).unwrap());
    assert!(!set_num_columns(&mut e, id, 2).unwrap());
    assert!(!put(&mut e, id, -1, 0, Column::Null).unwrap());
    assert!(!put(&mut e, id, 0, 1, Column::Null).unwrap());
}

#[test]
fn failed_row_preserves_heap_until_clear_and_native_clear_keeps_start() {
    let (mut e, id) = fixture(36, 2);
    assert!(alloc_row(&mut e, id).unwrap());
    assert!(put(&mut e, id, 0, 0, Column::Text(vec![])).unwrap());
    assert!(!put(&mut e, id, 0, 1, Column::Blob(vec![42])).unwrap());
    free_last_row(&mut e, id).unwrap();
    assert_eq!(num_rows(&mut e, id).unwrap(), 0);
    assert!(alloc_row(&mut e, id).unwrap());
    assert!(!put(&mut e, id, 0, 0, Column::Text(vec![])).unwrap());
    set_start_position(&mut e, id, 33).unwrap();
    native_clear(&mut e, id).unwrap();
    assert_eq!(start_position(&e, id).unwrap(), 33);
    assert!(set_num_columns(&mut e, id, 2).unwrap());
    assert!(alloc_row(&mut e, id).unwrap());
    assert!(put(&mut e, id, 0, 0, Column::Blob(vec![0; 4])).unwrap());
    assert!(!put(&mut e, id, 0, 0, Column::Blob(vec![1])).unwrap());
    assert_eq!(get_type(&mut e, id, 33, 0).unwrap(), 4);
    clear(&mut e, id).unwrap();
    assert_eq!(start_position(&e, id).unwrap(), 0);
    assert_eq!(num_rows(&mut e, id).unwrap(), 0);
}

#[test]
fn absolute_java_rows_and_native_conversions_preserve_column_types() {
    let (mut e, id) = fixture(2048, 5);
    assert!(alloc_row(&mut e, id).unwrap());
    set_start_position(&mut e, id, 55).unwrap();
    for (col, value) in [
        Column::Null,
        Column::Integer(i64::MIN),
        Column::Float(-1_234_567.125),
        Column::Text("0x20\0🦀".as_bytes().to_vec()),
        Column::Blob(vec![0, 0xff]),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(put(&mut e, id, 0, col as i32, value).unwrap());
        assert_eq!(get_type(&mut e, id, 55, col as i32).unwrap(), col as i32);
    }
    assert_eq!(get_string(&mut e, id, 55, 0).unwrap(), 0);
    assert_eq!(get_blob(&mut e, id, 55, 0).unwrap(), 0);
    assert_eq!(get_long(&mut e, id, 55, 0).unwrap(), 0);
    assert_eq!(get_long(&mut e, id, 55, 1).unwrap(), i64::MIN);
    assert_eq!(get_long(&mut e, id, 55, 2).unwrap(), -1_234_567);
    assert_eq!(get_long(&mut e, id, 55, 3).unwrap(), 32);
    assert_eq!(string(&mut e, id, 55, 1), i64::MIN.to_string());
    assert_eq!(string(&mut e, id, 55, 2), "-1.23457e+06");
    assert_eq!(string(&mut e, id, 55, 3), "0x20\0🦀");
    for (col, bytes) in [(3, "0x20\0🦀\0".as_bytes()), (4, &[0, 0xff][..])] {
        let blob = get_blob(&mut e, id, 55, col).unwrap();
        assert_eq!(arrays::primitive_bytes(&e, blob).unwrap(), bytes);
    }
    let err = get_long(&mut e, id, 55, 4).unwrap_err();
    assert_eq!(
        exception(&e, &err, throwable::SQLITE),
        "Unable to convert BLOB to long"
    );
    for (row, col) in [(54, 0), (56, 0), (55, -1), (55, 5)] {
        assert_eq!(get_type(&mut e, id, row, col).unwrap(), 0);
        let err = get_string(&mut e, id, row, col).unwrap_err();
        assert!(exception(&e, &err, throwable::ILLEGAL_STATE)
            .starts_with(&format!("Couldn't read row {}, col {col}", row - 55)));
    }
    close(&mut e, id).unwrap();
    assert_eq!(handle(&e, id).unwrap(), 0);
}

#[test]
fn held_reference_defers_release_and_closed_error_includes_pointer() {
    let (mut e, id) = fixture(0, 1);
    assert!(!alloc_row(&mut e, id).unwrap());
    acquire_reference(&mut e, id).unwrap();
    close(&mut e, id).unwrap();
    assert_ne!(handle(&e, id).unwrap(), 0);
    release_reference(&mut e, id).unwrap();
    assert_eq!(handle(&e, id).unwrap(), 0);
    assert_eq!(e.java_methods.windows.values.len(), 0);
    let err = num_rows(&mut e, id).unwrap_err();
    assert_eq!(
        exception(&e, &err, throwable::ILLEGAL_STATE),
        "attempt to re-open an already-closed object: <unnamed> {0}"
    );
    let err = new(&mut e, 0, -1).unwrap_err();
    assert_eq!(
        exception(&e, &err, "java/lang/IllegalArgumentException"),
        "Window size cannot be less than 0"
    );
}

#[test]
#[ignore = "requires Android 36 resources.arsc"]
fn resource_size_is_lazy_and_uses_kibibytes() {
    let mut e = dex_file::loader_fixture();
    e.configure_debug_store_enabled(false).unwrap();
    e.configure_hardware_timeout(None).unwrap();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    assert!(new_default(&mut e, 0).is_err());
    let path = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/android36-public-resources.arsc"
        )
        .into()
    });
    e.install_framework_resources(loader, &std::fs::read(path).unwrap())
        .unwrap();
    let id = new_default(&mut e, 0).unwrap();
    assert_eq!(
        e.java_methods.classes[OWNER].fields[&(SIZE.into(), "I".into())],
        Value::Int(2_097_152)
    );
    assert!(set_num_columns(&mut e, id, 1).unwrap());
    assert!(alloc_row(&mut e, id).unwrap());
    assert!(put(&mut e, id, 0, 0, Column::Blob(vec![16; 2_097_136])).unwrap());
    assert!(!alloc_row(&mut e, id).unwrap());
}

#[test]
fn text_decoding_uses_string16_rules_for_noncanonical_bytes() {
    let (mut e, id) = fixture(256, 1);
    assert!(alloc_row(&mut e, id).unwrap());
    for (bytes, expected) in [
        (
            vec![0x80, 0xc0, 0x80, 0xed, 0xa0, 0x80],
            vec![0x80, 0, 0xd800],
        ),
        (vec![0xf0, 0x80, 0x80, 0x81], vec![1]),
        (vec![0xe2, 0x41, 0x82], vec![0x2042]),
        (vec![b'x', 0xe0, 0x80], vec![]),
    ] {
        assert!(put(&mut e, id, 0, 0, Column::Text(bytes.clone())).unwrap());
        let text = get_string(&mut e, id, 0, 0).unwrap();
        assert_eq!(&*strings::contents(&e, text).unwrap(), expected);
        let raw = get_blob(&mut e, id, 0, 0).unwrap();
        assert_eq!(
            arrays::primitive_bytes(&e, raw).unwrap(),
            [bytes, vec![0]].concat()
        );
    }
}
