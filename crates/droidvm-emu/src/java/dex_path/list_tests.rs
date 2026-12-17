use crate::java::{
    array_list, arrays, bootstrap::concurrent_map, dex_file, file, instances::Construction,
    values::Value,
};
use crate::{java_properties::fixture_plan, jni, strings, Engine, Error};

const APK: &str = "/app/base.apk";
const FILE: &str = "Ljava/io/File;";
const LIST: &str = "Ljava/util/List;";
const DEX_ARRAY: &str = "[Ldalvik/system/DexPathList$Element;";
const NATIVE_ARRAY: &str = "[Ldalvik/system/DexPathList$NativeLibraryElement;";

pub(super) fn fixture() -> (Engine, u64) {
    let mut e = concurrent_map::tests::fixture();
    e.java_methods.archive = dex_file::sample_engine().java_methods.archive;
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(fixture_plan(&[])).unwrap();
    e.mount_apk_snapshot(APK).unwrap();
    e.mount_read_only(b"/lib", []).unwrap();
    e.mount_read_only(b"/app/lib", []).unwrap();
    let loader = e.boot_class_loader().unwrap();
    (e, loader)
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let object = &e.java_instances.values[&id];
    let Value::Reference(value) = object.fields[&(object.class.clone(), name.into(), ty.into())]
    else {
        panic!("expected a reference for {name}");
    };
    value
}

fn text(e: &Engine, id: u64) -> String {
    String::from_utf16(&strings::contents(e, id).unwrap()).unwrap()
}

fn path(e: &Engine, id: u64) -> String {
    text(e, file::path(e, id).unwrap())
}

#[test]
fn installed_path_list_keeps_application_and_system_paths_separate_and_searches_in_order() {
    let (mut e, loader) = fixture();
    let search = "/app/lib:/app/base.apk:/app/base.apk!/lib/arm64-v8a";
    let (list, dex) = e
        .open_installed_dex_path_list_without_oat(loader, APK, Some(search))
        .unwrap();
    let object = &e.java_instances.values[&list];
    assert_eq!(object.class, "dalvik/system/DexPathList");
    assert_eq!(object.construction, Construction::Complete);
    assert_eq!(
        reference(&e, list, "definingContext", "Ljava/lang/ClassLoader;"),
        loader
    );
    assert_eq!(
        reference(
            &e,
            list,
            "dexElementsSuppressedExceptions",
            "[Ljava/io/IOException;"
        ),
        0
    );
    let elements = reference(&e, list, "dexElements", DEX_ARRAY);
    assert_eq!(arrays::descriptor(&e, elements), Some(DEX_ARRAY));
    assert_eq!(arrays::length(&e, elements).unwrap(), 1);
    let element = arrays::get_reference(&e, elements, 0).unwrap();
    assert_eq!(
        reference(&e, element, "dexFile", "Ldalvik/system/DexFile;"),
        dex
    );
    assert_eq!(path(&e, reference(&e, element, "path", FILE)), APK);

    let app = reference(&e, list, "nativeLibraryDirectories", LIST);
    let system = reference(&e, list, "systemNativeLibraryDirectories", LIST);
    assert_ne!(app, system);
    let app = array_list::contents(&e, app).unwrap();
    let system = array_list::contents(&e, system).unwrap();
    assert_eq!(
        app.iter().map(|&id| path(&e, id)).collect::<Vec<_>>(),
        search.split(':').collect::<Vec<_>>()
    );
    assert_eq!(system.len(), 1);
    assert_eq!(path(&e, system[0]), "/lib");

    // The plain APK component is a regular file. Only its ZIP directory becomes a search element.
    let native = reference(&e, list, "nativeLibraryPathElements", NATIVE_ARRAY);
    assert_eq!(arrays::descriptor(&e, native), Some(NATIVE_ARRAY));
    assert_eq!(arrays::length(&e, native).unwrap(), 3);
    let [dir, zip, sys] = [0, 1, 2].map(|i| arrays::get_reference(&e, native, i).unwrap());
    for (entry, original) in [(dir, app[0]), (sys, system[0])] {
        assert_eq!(reference(&e, entry, "path", FILE), original);
        assert_eq!(reference(&e, entry, "zipDir", "Ljava/lang/String;"), 0);
    }
    assert_eq!(path(&e, reference(&e, zip, "path", FILE)), APK);
    assert_eq!(
        text(&e, reference(&e, zip, "zipDir", "Ljava/lang/String;")),
        "lib/arm64-v8a"
    );

    // The definingContext field does not bind the DEX to the VM's class lookup.
    let other = e.open_mounted_apk_dex_without_oat(APK).unwrap();
    e.bind_apk_dex(other).unwrap();
    e.close_apk_dex(other).unwrap();
    e.bind_apk_dex(dex).unwrap();
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn installed_path_list_requires_a_loader_and_keeps_system_paths_without_an_app_search_path() {
    let (mut e, loader) = fixture();
    let Err(Error::UncaughtJavaException { object }) =
        e.open_installed_dex_path_list_without_oat(0, APK, None)
    else {
        panic!("null defining context must throw");
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    let (list, dex) = e
        .open_installed_dex_path_list_without_oat(loader, APK, None)
        .unwrap();
    let app = reference(&e, list, "nativeLibraryDirectories", LIST);
    assert_eq!(array_list::contents(&e, app).unwrap(), Vec::<u64>::new());
    let native = reference(&e, list, "nativeLibraryPathElements", NATIVE_ARRAY);
    assert_eq!(arrays::length(&e, native).unwrap(), 1);
    let sys = arrays::get_reference(&e, native, 0).unwrap();
    assert_eq!(path(&e, reference(&e, sys, "path", FILE)), "/lib");
    e.close_apk_dex(dex).unwrap();
}
