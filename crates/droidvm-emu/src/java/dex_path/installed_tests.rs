use crate::java::{arrays, dex_file::sample_engine, file, instances::Construction, values::Value};
use crate::{strings, Engine};

const APK: &str = "/guest/app/base.apk";
const ELEMENT: &str = "dalvik/system/DexPathList$Element";
const DEX: &str = "dalvik/system/DexFile";
const BOX: &str = "Ljava/lang/Boolean;";

fn fixture() -> Engine {
    let mut e = sample_engine();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    e
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let object = &e.java_instances.values[&id];
    let Value::Reference(value) = object.fields[&(object.class.clone(), name.into(), ty.into())]
    else {
        panic!("expected a reference for {name}");
    };
    value
}

#[test]
fn installed_element_retains_the_read_only_file_and_unbound_dex_file() {
    let mut e = fixture();
    e.mount_apk_snapshot(APK).unwrap();
    let (array, dex) = e.open_installed_apk_elements_without_oat(APK).unwrap();
    assert_eq!(
        arrays::descriptor(&e, array),
        Some("[Ldalvik/system/DexPathList$Element;")
    );
    assert_eq!(arrays::length(&e, array).unwrap(), 1);
    let element = arrays::get_reference(&e, array, 0).unwrap();
    let path = reference(&e, element, "path", "Ljava/io/File;");
    for (id, class) in [(element, ELEMENT), (dex, DEX), (path, "java/io/File")] {
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, class);
        assert_eq!(instance.construction, Construction::Complete);
    }
    assert_eq!(
        reference(&e, element, "dexFile", "Ldalvik/system/DexFile;"),
        dex
    );
    let fields = &e.java_instances.values[&element].fields;
    assert_eq!(
        fields[&(ELEMENT.into(), "initialized".into(), "Z".into())],
        Value::Boolean(false)
    );
    assert_eq!(
        fields[&(ELEMENT.into(), "pathIsDirectory".into(), BOX.into())],
        e.java_methods.classes["java/lang/Boolean"].fields[&("FALSE".into(), BOX.into())]
    );
    let name = file::path(&e, path).unwrap();
    assert_eq!(reference(&e, dex, "mFileName", "Ljava/lang/String;"), name);
    assert_eq!(
        String::from_utf16(&strings::contents(&e, name).unwrap()).unwrap(),
        APK
    );
    for (method, expected) in [
        ("isFile", true),
        ("isDirectory", false),
        ("canRead", true),
        ("canWrite", false),
    ] {
        assert_eq!(
            file::access::check(&mut e, path, method).unwrap(),
            expected,
            "{method}"
        );
    }

    // Binding another open succeeds only if constructing the elements left the choice to us.
    let other = e.open_mounted_apk_dex_without_oat(APK).unwrap();
    assert_ne!(other, dex);
    e.bind_apk_dex(other).unwrap();
    assert!(e.bind_apk_dex(dex).is_err());
    e.close_apk_dex(other).unwrap();
    e.bind_apk_dex(dex).unwrap();
    e.close_apk_dex(dex).unwrap();
    assert_eq!(reference(&e, dex, "mCookie", "Ljava/lang/Object;"), 0);
}

#[test]
fn installed_elements_require_one_exact_snapshot_path() {
    use droidvm_fs::FileSource;
    let mut e = fixture();
    assert!(e.open_installed_apk_elements_without_oat(APK).is_err());
    e.mount_apk_snapshot(APK).unwrap();
    // Even an identical, readable APK in an ordinary mount is not the installed snapshot.
    let bytes = e.java_methods.archive.as_ref().unwrap().read().unwrap();
    e.mount_read_only(b"/copy", [(b"base.apk".to_vec(), bytes)])
        .unwrap();
    for path in [
        "",
        ":",
        ":/guest/app/base.apk",
        "/guest/app/base.apk:",
        "/guest/app/base.apk:/guest/app/base.apk",
        "/copy/base.apk",
    ] {
        assert!(
            e.open_installed_apk_elements_without_oat(path).is_err(),
            "{path:?}"
        );
    }
    let (_, dex) = e.open_installed_apk_elements_without_oat(APK).unwrap();
    e.bind_apk_dex(dex).unwrap();
    e.close_apk_dex(dex).unwrap();
}
