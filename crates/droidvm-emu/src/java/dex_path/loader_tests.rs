use super::list_tests::fixture;
use crate::java::{arrays, instances::Construction, values::Value};
use crate::{Engine, Error};

const APK: &str = "/app/base.apk";
const DATA: &str = "/data/user/0/example";
const LOADER: &str = "java/lang/ClassLoader";
const BASE: &str = "dalvik/system/BaseDexClassLoader";
const PATH: &str = "dalvik/system/PathClassLoader";
const LIST: &str = "dalvik/system/DexPathList";

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) =
        e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
    else {
        panic!("expected a reference for {owner}.{name}");
    };
    value
}

#[test]
fn installed_path_class_loader_keeps_its_boot_parent_and_owns_a_self_referencing_path_list() {
    let (mut e, boot) = fixture();
    let (id, dex) = e
        .open_installed_path_class_loader_without_oat(APK, Some("/app/lib"), DATA)
        .unwrap();
    assert_eq!(e.boot_class_loader().unwrap(), boot);
    assert_ne!(id, boot);
    let loader = &e.java_instances.values[&id];
    assert_eq!(loader.class, PATH);
    assert_eq!(loader.construction, Construction::Complete);
    for owner in ["java/lang/Object", LOADER, BASE, PATH] {
        assert!(loader.constructed_owners.contains(owner), "{owner}");
    }
    assert_eq!(
        reference(&e, id, LOADER, "parent", "Ljava/lang/ClassLoader;"),
        boot
    );
    for name in ["sharedLibraryLoaders", "sharedLibraryLoadersAfter"] {
        assert_eq!(reference(&e, id, BASE, name, "[Ljava/lang/ClassLoader;"), 0);
    }
    let list = reference(&e, id, BASE, "pathList", "Ldalvik/system/DexPathList;");
    let object = &e.java_instances.values[&list];
    assert_eq!(object.class, LIST);
    assert_eq!(object.construction, Construction::Complete);
    assert_eq!(
        reference(&e, list, LIST, "definingContext", "Ljava/lang/ClassLoader;"),
        id
    );
    let elements = reference(
        &e,
        list,
        LIST,
        "dexElements",
        "[Ldalvik/system/DexPathList$Element;",
    );
    assert_eq!(arrays::length(&e, elements).unwrap(), 1);
    let entry = arrays::get_reference(&e, elements, 0).unwrap();
    assert_eq!(
        reference(
            &e,
            entry,
            "dalvik/system/DexPathList$Element",
            "dexFile",
            "Ldalvik/system/DexFile;"
        ),
        dex
    );

    // A different open can still be bound while the loader's own DexFile is live.
    let other = e.open_mounted_apk_dex_without_oat(APK).unwrap();
    e.bind_apk_dex(other).unwrap();
    e.close_apk_dex(other).unwrap();
    e.bind_apk_dex(dex).unwrap();
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn installed_path_class_loader_rejects_missing_or_relative_data_and_closes_secondary_dex() {
    let (mut e, _) = fixture();
    for data in ["", "data/user/0/example"] {
        assert!(e
            .open_installed_path_class_loader_without_oat(APK, None, data)
            .is_err());
    }

    // ART uses a literal path prefix, including when it ends inside a component.
    for apk in [
        "/data/user/0/example/code_cache/secondary.apk",
        "/data/user/0/example2/base.apk",
    ] {
        e.mount_apk_snapshot(apk).unwrap();
        assert!(matches!(
            e.open_installed_path_class_loader_without_oat(apk, None, DATA),
            Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("secondary DEX")
        ));
        for object in e.java_instances.values.values() {
            assert_ne!(object.class, PATH);
            if object.class == "dalvik/system/DexFile" {
                for name in ["mCookie", "mInternalCookie"] {
                    assert_eq!(
                        object.fields[&(
                            object.class.clone(),
                            name.into(),
                            "Ljava/lang/Object;".into()
                        )],
                        Value::Reference(0)
                    );
                }
            }
        }
    }

    let (_, dex) = e
        .open_installed_path_class_loader_without_oat(APK, None, DATA)
        .unwrap();
    e.bind_apk_dex(dex).unwrap();
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn runtime_uses_soname_only_after_exhausting_the_known_paths() {
    let (mut e, _) = fixture();
    e.mount_read_only(
        b"/other",
        [(b"libdemo.so".to_vec(), std::sync::Arc::from([]))],
    )
    .unwrap();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat(APK, Some("/other"), DATA)
        .unwrap();
    for (name, expected) in [("demo", "/other/libdemo.so"), ("missing", "libmissing.so")] {
        let name = e.new_string(name).unwrap();
        let path = super::loader::library_filename(&mut e, loader, name).unwrap();
        assert_eq!(
            crate::strings::contents(&e, path).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
    }
    assert!(e.modules.is_empty());
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn replacing_dex_elements_blocks_binding_and_new_lookups_but_preserves_loaded_classes() {
    use crate::java::{archive, class_queries, dex_file, fields, types};
    use droidvm_apk::dex::MemberReference;

    const LOCATION: &str = "/guest/base.apk";
    const ARRAY: &str = "[Ldalvik/system/DexPathList$Element;";
    let mut e = dex_file::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat(LOCATION, None, "/guest/data")
        .unwrap();
    let list = reference(&e, loader, BASE, "pathList", "Ldalvik/system/DexPathList;");
    let original = reference(&e, list, LIST, "dexElements", ARRAY);
    let (foreign, other_dex) = e.open_installed_apk_elements_without_oat(LOCATION).unwrap();
    assert_ne!(dex, other_dex);
    let target = MemberReference {
        owner: format!("L{LIST};"),
        name: "dexElements".into(),
        descriptor: ARRAY.into(),
    };
    let replace = |e: &mut Engine, array| {
        fields::write_instance(
            e,
            LIST,
            "<jni>",
            &target,
            2,
            list,
            fields::Operand::Reference(array),
        )
        .unwrap();
    };

    // Both arrays have the correct component type and identical APK bytes.
    replace(&mut e, foreign);
    assert!(e.bind_apk_class_loader(loader, dex).is_err());
    replace(&mut e, original);
    e.bind_apk_class_loader(loader, dex).unwrap();
    replace(&mut e, foreign);
    assert!(archive::load_if_present(&mut e, "test/Class").is_err());
    assert!(!e.java_methods.classes.contains_key("test/Class"));

    replace(&mut e, original);
    let mirror = types::resolve(&mut e, "test/Class", "Ltest/Class;").unwrap();
    assert_eq!(class_queries::class_loader(&mut e, mirror).unwrap(), loader);
    assert!(!archive::load_if_present(&mut e, "test/Other").unwrap());

    // Changing a slot in place also invalidates lookup, even though the array ID is unchanged.
    let entry = arrays::get_reference(&e, original, 0).unwrap();
    let other_entry = arrays::get_reference(&e, foreign, 0).unwrap();
    arrays::put_reference(&mut e, original, 0, other_entry).unwrap();
    assert!(archive::load_if_present(&mut e, "test/Other").is_err());
    assert_eq!(
        types::resolve(&mut e, "test/Class", "Ltest/Class;").unwrap(),
        mirror
    );
    assert_eq!(class_queries::class_loader(&mut e, mirror).unwrap(), loader);

    arrays::put_reference(&mut e, original, 0, entry).unwrap();
    assert!(!archive::load_if_present(&mut e, "test/Other").unwrap());
    e.close_apk_dex(other_dex).unwrap();
    e.close_apk_dex(dex).unwrap();
    assert_eq!(class_queries::class_loader(&mut e, mirror).unwrap(), loader);
}
