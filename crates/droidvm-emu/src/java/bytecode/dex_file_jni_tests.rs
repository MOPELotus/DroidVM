use super::file_jni_tests::{call, method, string};
use crate::java::{arrays, dex_file::sample_engine, values::Value};
use crate::{jni, Engine};

const DEX: &str = "dalvik/system/DexFile";
const APK: &str = "/guest/base.apk";
const OBJECT: &str = "Ljava/lang/Object;";
const STRING: &str = "Ljava/lang/String;";

fn field(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) =
        e.java_instances.values[&id].fields[&(DEX.into(), name.into(), ty.into())]
    else {
        panic!("expected DexFile reference field {name}");
    };
    value
}

#[test]
fn dex_file_jni_preserves_filename_identity_across_repeated_close_without_oat() {
    let mut e = sample_engine();
    jni::install_jvm(&mut e).unwrap();
    let object = e.open_apk_dex_without_oat(APK).unwrap();
    let mirror = e.intern_class(DEX).unwrap();
    let class = call(&mut e, 21, &[mirror]);
    let receiver = call(&mut e, 25, &[object]);
    let original = field(&e, object, "mFileName", STRING);
    let retained = call(&mut e, 21, &[original]);
    let get_name = method(&mut e, class, "getName", "()Ljava/lang/String;");
    let to_string = method(&mut e, class, "toString", "()Ljava/lang/String;");
    let backed = method(&mut e, class, "isBackedByOatFile", "()Z");
    let close = method(&mut e, class, "close", "()V");

    let check_names = |e: &mut Engine, variant: u32| {
        assert_eq!(field(e, object, "mFileName", STRING), original);
        for id in [get_name, to_string] {
            let result = call(e, 34 + variant, &[receiver, id, 0]);
            assert_eq!(jni::pending(e), None);
            assert_eq!(string(e, result), APK);
            assert_eq!(call(e, 24, &[result, retained]), 1); // IsSameObject
            call(e, 23, &[result]);
        }
    };

    let cookie = field(&e, object, "mCookie", OBJECT);
    assert_eq!(field(&e, object, "mInternalCookie", OBJECT), cookie);
    assert_eq!(arrays::descriptor(&e, cookie), Some("[J"));
    let bytes = arrays::primitive_bytes(&e, cookie).unwrap();
    assert_eq!(&bytes[..8], &[0; 8]); // OAT slot
    assert!(bytes[8..].iter().any(|&b| b != 0));
    let size = bytes.len();
    for variant in 0..3 {
        check_names(&mut e, variant);
        assert_eq!(call(&mut e, 37 + variant, &[receiver, backed, 0]), 0);
        assert_eq!(jni::pending(&e), None);
    }

    for variant in 0..3 {
        call(&mut e, 61 + variant, &[receiver, close, 0]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(field(&e, object, "mCookie", OBJECT), 0);
        assert_eq!(field(&e, object, "mInternalCookie", OBJECT), 0);
        assert_eq!(arrays::primitive_bytes(&e, cookie).unwrap(), vec![0; size]);
        check_names(&mut e, variant);
    }
}

#[test]
fn dex_path_element_constructors_keep_original_references_and_cache_directory_status() {
    use crate::java::{boxed::BOOLEAN, constructors::throwable, instances::Construction};
    const ELEMENT: &str = "dalvik/system/DexPathList$Element";
    const BOX: &str = "Ljava/lang/Boolean;";

    let mut e = sample_engine();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    e.mount_read_only(
        b"/guest",
        [(b"base.apk".to_vec(), std::sync::Arc::from([]))],
    )
    .unwrap();
    jni::install_jvm(&mut e).unwrap();
    let object = e.open_apk_dex_without_oat(APK).unwrap();
    let dex = call(&mut e, 25, &[object]);
    let class = e.intern_class(ELEMENT).unwrap();
    let single = method(&mut e, class, "<init>", "(Ldalvik/system/DexFile;)V");
    let pair = method(
        &mut e,
        class,
        "<init>",
        "(Ldalvik/system/DexFile;Ljava/io/File;)V",
    );
    assert_ne!(single, pair);
    let file_class = e.intern_class("java/io/File").unwrap();
    let file_init = method(&mut e, file_class, "<init>", "(Ljava/lang/String;)V");
    let [directory, archive] = ["/guest", APK].map(|path| {
        let text = e.new_string(path).unwrap();
        let file = call(&mut e, 28, &[file_class, file_init, text]);
        assert_eq!(jni::pending(&e), None);
        assert_ne!(file, 0);
        file
    });

    for (ctor, source, path, cached) in [
        (single, dex, 0, None),
        (pair, dex, 0, None),
        (pair, 0, directory, Some("TRUE")),
        (pair, 0, archive, Some("FALSE")),
        (pair, dex, directory, Some("TRUE")),
        (pair, dex, archive, Some("FALSE")),
    ] {
        let args = [class, ctor, source, path];
        let count = if ctor == single { 3 } else { 4 };
        let handle = call(&mut e, 28, &args[..count]);
        assert_eq!(jni::pending(&e), None);
        let id = jni::resolve_reference(&e, handle).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, ELEMENT);
        assert_eq!(instance.construction, Construction::Complete);
        let read =
            |name: &str, ty: &str| &instance.fields[&(ELEMENT.into(), name.into(), ty.into())];
        assert_eq!(
            read("dexFile", "Ldalvik/system/DexFile;"),
            &Value::Reference(if source == 0 { 0 } else { object })
        );
        assert_eq!(
            read("path", "Ljava/io/File;"),
            &Value::Reference(jni::resolve_reference(&e, path).unwrap())
        );
        assert_eq!(read("initialized", "Z"), &Value::Boolean(false));
        let directory_flag = read("pathIsDirectory", BOX);
        match cached {
            None => assert_eq!(directory_flag, &Value::Reference(0)),
            Some(name) => assert_eq!(
                directory_flag,
                &e.java_methods.classes[BOOLEAN].fields[&(name.into(), BOX.into())]
            ),
        }
    }

    for args in [&[class, single, 0][..], &[class, pair, 0, 0][..]] {
        assert_eq!(call(&mut e, 28, args), 0);
        assert_eq!(
            e.pending_exception_class(),
            Some("java/lang/NullPointerException")
        );
        let exception = jni::pending(&e).unwrap();
        call(&mut e, 17, &[]);
        let message = throwable::message(&mut e, exception).unwrap();
        let handle = call(&mut e, 25, &[message]);
        assert_eq!(
            string(&mut e, handle),
            "Either dexFile or path must be non-null"
        );
    }
}
