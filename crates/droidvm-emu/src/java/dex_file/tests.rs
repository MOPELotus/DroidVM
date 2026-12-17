//! Open the verified APK snapshot at an explicit guest location without an OAT file.
use crate::java::{archive, arrays, instances::Construction, values::Value};
use crate::{strings, Engine};
use std::sync::Arc;

const APK: &str = "/guest/base.apk";
const DEX: &str = "dalvik/system/DexFile";
const OBJECT: &str = "Ljava/lang/Object;";

pub(super) fn dex() -> Vec<u8> {
    let mut bytes = vec![0; 112];
    bytes[..8].copy_from_slice(b"dex\n035\0");
    bytes[32..36].copy_from_slice(&112_u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&112_u32.to_le_bytes());
    bytes[40..44].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
    // Python zlib.adler32(bytes[12:]) for this header with zero signature.
    bytes[8..12].copy_from_slice(&0x9150_01f5_u32.to_le_bytes());
    bytes
}

pub(super) fn fixture(entries: &[(&str, Vec<u8>)]) -> Engine {
    let (_dir, path, digest) = archive::tests::apk(entries);
    let archive = archive::Archive::open(&path, &digest).unwrap();
    let mut e = Engine::new().unwrap();
    e.java_methods.archive = Some(Arc::new(archive));
    e
}

fn field(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) =
        e.java_instances.values[&id].fields[&(DEX.into(), name.into(), ty.into())]
    else {
        panic!("expected DexFile reference field {name}");
    };
    value
}

fn cookie(e: &Engine, id: u64, count: usize) -> (u64, Vec<u64>) {
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.class, DEX);
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.finalizer.is_some());
    let name = field(e, id, "mFileName", "Ljava/lang/String;");
    assert_eq!(
        String::from_utf16(&strings::contents(e, name).unwrap()).unwrap(),
        APK
    );

    let array = field(e, id, "mCookie", OBJECT);
    assert_eq!(array, field(e, id, "mInternalCookie", OBJECT));
    assert_eq!(arrays::descriptor(e, array), Some("[J"));
    assert_eq!(arrays::length(e, array).unwrap(), count + 1);
    let words: Vec<_> = arrays::primitive_bytes(e, array)
        .unwrap()
        .chunks_exact(8)
        .map(|word| u64::from_le_bytes(word.try_into().unwrap()))
        .collect();
    assert_eq!(words[0], 0, "OAT slot");
    let handles = words[1..].to_vec();
    for (index, handle) in handles.iter().enumerate() {
        assert_ne!(*handle, 0);
        assert!(!handles[..index].contains(handle));
    }
    (array, handles)
}

fn close_twice(e: &mut Engine, id: u64, array: u64) {
    let length = arrays::length(e, array).unwrap();
    for _ in 0..2 {
        e.close_apk_dex(id).unwrap();
        assert_eq!(field(e, id, "mCookie", OBJECT), 0);
        assert_eq!(field(e, id, "mInternalCookie", OBJECT), 0);
        // Observe the previously retained long[] itself after both fields were cleared.
        assert_eq!(arrays::length(e, array).unwrap(), length);
        assert_eq!(
            arrays::primitive_bytes(e, array).unwrap(),
            vec![0; 8 * length]
        );
    }
}

#[test]
fn independent_opens_of_the_same_multidex_snapshot_release_only_their_own_handles() {
    // Identical DEX bytes still occupy separate positions on the class path.
    let mut e = fixture(&[("classes2.dex", dex()), ("classes.dex", dex())]);
    let first = e.open_apk_dex_without_oat(APK).unwrap();
    let second = e.open_apk_dex_without_oat(APK).unwrap();
    assert_ne!(first, second);
    let (a, first_handles) = cookie(&e, first, 2);
    let (b, second_handles) = cookie(&e, second, 2);
    assert_ne!(a, b);
    assert!(first_handles.iter().all(|h| !second_handles.contains(h)));

    close_twice(&mut e, first, a);
    assert_eq!(cookie(&e, second, 2), (b, second_handles));
    close_twice(&mut e, second, b);
}

#[test]
fn a_missing_multidex_ordinal_ends_the_cookie_before_later_invalid_entries() {
    let mut e = fixture(&[("classes3.dex", vec![0; 112]), ("classes.dex", dex())]);
    let id = e.open_apk_dex_without_oat(APK).unwrap();
    let (array, _) = cookie(&e, id, 1);
    close_twice(&mut e, id, array);
}

#[test]
fn a_bad_checksum_in_any_contiguous_dex_rejects_the_verified_apk() {
    let mut damaged = dex();
    damaged[12] ^= 1; // covered by Adler-32, outside the parsed metadata tables
    let parsed = droidvm_apk::dex::Dex::parse(&damaged).unwrap();
    assert!(parsed.verify_checksum().is_err());
    for entries in [
        [("classes.dex", damaged.clone()), ("classes2.dex", dex())],
        [("classes.dex", dex()), ("classes2.dex", damaged)],
    ] {
        let mut e = fixture(&entries);
        assert!(e.open_apk_dex_without_oat(APK).is_err());
    }
}

fn slot(e: &Engine, arr: u64, index: i32) -> u64 {
    u64::from_le_bytes(
        arrays::element(e, arr, index)
            .unwrap()
            .1
            .try_into()
            .unwrap(),
    )
}

#[test]
fn corrupted_cookie_does_not_allow_partial_release_or_cross_open_aliasing() {
    let mut e = fixture(&[("classes.dex", dex()), ("classes2.dex", dex())]);
    for path in ["", "/", "/../a", "path", "/a//b", "/a/", "/a\0b"] {
        assert!(e.open_apk_dex_without_oat(path).is_err());
    }
    let id = e.open_apk_dex_without_oat(APK).unwrap();
    let (arr, handles) = cookie(&e, id, 2);
    let other = e.open_apk_dex_without_oat(APK).unwrap();
    let (other_arr, foreign) = cookie(&e, other, 2);
    for (i, bad, good) in [(0, 1, 0), (2, foreign[1], handles[1]), (2, 0, handles[1])] {
        arrays::put_element(&mut e, arr, i, "[J", &bad.to_le_bytes()).unwrap();
        assert!(e.close_apk_dex(id).is_err());
        assert!(e.bind_apk_dex(id).is_err());
        assert_eq!(slot(&e, arr, 1), handles[0]);
        assert_eq!(field(&e, id, "mCookie", OBJECT), arr);
        arrays::put_element(&mut e, arr, i, "[J", &good.to_le_bytes()).unwrap();
    }
    close_twice(&mut e, id, arr);
    assert!(e.bind_apk_dex(id).is_err());
    assert_eq!(cookie(&e, other, 2), (other_arr, foreign));
    close_twice(&mut e, other, other_arr);
}

pub(super) fn class_dex() -> Vec<u8> {
    let mut sample = crate::java::tests::minimal_dex();
    let (a, b) = sample[12..].iter().fold((1u32, 0u32), |(a, b), c| {
        let n = (a + u32::from(*c)) % 65521;
        (n, (b + n) % 65521)
    });
    sample[8..12].copy_from_slice(&(b << 16 | a).to_le_bytes());
    sample
}

#[test]
fn bound_class_pins_only_its_own_record_until_a_close_retry() {
    let mut e = fixture(&[("classes.dex", dex()), ("classes2.dex", class_dex())]);
    let id = e.open_apk_dex_without_oat(APK).unwrap();
    let (arr, handles) = cookie(&e, id, 2);
    e.bind_apk_dex(id).unwrap();
    let other = e.open_apk_dex_without_oat(APK).unwrap();
    assert!(e.bind_apk_dex(other).is_err());
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
    let (other_arr, _) = cookie(&e, other, 2);
    close_twice(&mut e, other, other_arr);
    for _ in 0..2 {
        e.close_apk_dex(id).unwrap();
        assert_eq!(field(&e, id, "mCookie", OBJECT), 0);
        assert_eq!(field(&e, id, "mInternalCookie", OBJECT), arr);
        assert_eq!(slot(&e, arr, 1), 0);
        assert_eq!(slot(&e, arr, 2), handles[1]);
        archive::ensure_loaded(&mut e, "test/Class").unwrap();
        assert!(archive::load_if_present(&mut e, "test/Other").is_err());
    }
    // Simulate the last class root being unloaded, without pretending to run GC.
    e.java_methods.classes.remove("test/Class").unwrap();
    close_twice(&mut e, id, arr);
    assert!(archive::load_if_present(&mut e, "test/Class").is_err());
    let new = e.open_apk_dex_without_oat(APK).unwrap();
    e.bind_apk_dex(new).unwrap();
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
}

#[test]
fn failed_element_initialization_closes_the_unpublished_dex() {
    use crate::java::{classes::State, constructors::path_element::RESOURCE};
    let mut e = super::sample_engine();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    e.mount_apk_snapshot(APK).unwrap();
    e.java_methods.classes.get_mut(RESOURCE).unwrap().state = State::FailureUnavailable;
    assert!(e.open_installed_apk_elements_without_oat(APK).is_err());
    let store = &e.java_methods.dex_files;
    assert_eq!(store.next, 1);
    assert!(store.files.is_empty());
    assert!(store.active.is_none());
}

#[test]
fn missing_system_library_namespace_closes_unbound_dex_before_retry() {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    e.java_methods.archive = super::sample_engine().java_methods.archive;
    crate::jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    e.mount_apk_snapshot(APK).unwrap();
    let loader = e.boot_class_loader().unwrap();
    assert!(
        matches!(e.open_installed_dex_path_list_without_oat(loader, APK, None),
        Err(crate::Error::UnsupportedImport(reason)) if reason.starts_with("access unmodeled guest path: "))
    );
    let store = &e.java_methods.dex_files;
    assert_eq!(store.next, 1);
    assert!(store.files.is_empty());
    assert!(store.active.is_none());
    e.mount_read_only(b"/lib", []).unwrap();
    let (_, dex) = e
        .open_installed_dex_path_list_without_oat(loader, APK, None)
        .unwrap();
    assert!(e.java_methods.dex_files.active.is_none());
    e.close_apk_dex(dex).unwrap();
    assert!(e.java_methods.dex_files.files.is_empty());
}

#[test]
fn only_the_exact_open_can_publish_its_own_defining_loader() {
    let mut e = super::loader_fixture();
    let (loader, id) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    let (other, copy) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    let mirror = e.intern_class("test/Class").unwrap();
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
    assert!(e.bind_apk_class_loader(other, id).is_err());
    assert!(e.bind_apk_class_loader(loader, copy).is_err());
    assert!(e.java_methods.dex_files.active.is_none());
    e.bind_apk_dex(id).unwrap();
    assert!(crate::java::class_queries::class_loader(&mut e, mirror).is_err());
    e.bind_apk_class_loader(loader, id).unwrap();
    assert!(e.bind_apk_class_loader(other, copy).is_err());
    e.close_apk_dex(copy).unwrap();
    e.close_apk_dex(id).unwrap();
    assert!(e.bind_apk_class_loader(loader, id).is_err());
    assert_eq!(
        crate::java::class_queries::class_loader(&mut e, mirror).unwrap(),
        loader
    );
    assert!(archive::load_if_present(&mut e, "test/Other").is_err());
}

#[test]
fn restoring_a_retained_cookie_does_not_reopen_the_closed_dex() {
    let mut e = super::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
    let cookie = field(&e, dex, "mCookie", OBJECT);
    let replace = |e: &mut Engine, value| {
        super::assign(e, dex, DEX, "mCookie", OBJECT, Value::Reference(value)).unwrap();
    };
    replace(&mut e, 0);
    assert!(e.close_apk_dex(dex).is_err());
    replace(&mut e, cookie);
    e.close_apk_dex(dex).unwrap();
    assert_eq!(field(&e, dex, "mInternalCookie", OBJECT), cookie);
    replace(&mut e, cookie);
    assert!(e.bind_apk_class_loader(loader, dex).is_err());
    assert!(archive::load_if_present(&mut e, "test/Other").is_err());
    replace(&mut e, 0);
    e.close_apk_dex(dex).unwrap();
    archive::ensure_loaded(&mut e, "test/Class").unwrap();
    e.java_methods.classes.remove("test/Class").unwrap();
    e.close_apk_dex(dex).unwrap();
    assert_eq!(field(&e, dex, "mInternalCookie", OBJECT), 0);
}

#[test]
fn installed_jni_loading_is_opt_in_and_cannot_move_between_loaders() {
    let mut e = super::loader_fixture();
    let (loader, id) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    let (other, copy) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    assert!(e.enable_installed_jni_loading(loader).is_err());
    e.bind_apk_class_loader(loader, id).unwrap();
    assert!(e.enable_installed_jni_loading(other).is_err());
    e.enable_installed_jni_loading(loader).unwrap();
    assert!(e.enable_installed_jni_loading(loader).is_err());
    e.bind_apk_dex(id).unwrap();
    e.bind_apk_class_loader(loader, id).unwrap();
    e.close_apk_dex(id).unwrap();
    assert!(e.bind_apk_class_loader(other, copy).is_err());
    assert!(e.bind_apk_dex(copy).is_err());
    assert_eq!(e.java_methods.dex_files.active, Some(id));
    assert!(archive::load_if_present(&mut e, "test/Class").is_err());
    e.close_apk_dex(copy).unwrap();
    assert!(e.modules.is_empty());
}

#[test]
fn installation_paths_belong_to_the_published_open_and_require_its_original_location() {
    let mut e = super::loader_fixture();
    let (other, copy) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/data")
        .unwrap();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat(APK, None, "/guest/private")
        .unwrap();
    assert!(e.installed_apk_paths(loader).is_err());
    e.bind_apk_class_loader(loader, dex).unwrap();
    assert!(e.installed_apk_paths(other).is_err());
    assert!(e.primary_arm64_directory(other).is_err());
    assert_eq!(e.primary_arm64_directory(loader).unwrap(), None);
    e.close_apk_dex(copy).unwrap();
    assert_eq!(
        e.installed_apk_paths(loader).unwrap(),
        (APK, "/guest/private")
    );
    let key = (
        super::OWNER.into(),
        "mFileName".into(),
        "Ljava/lang/String;".into(),
    );
    let changed = e.new_string("/guest/changed.apk").unwrap();
    let original = e
        .java_instances
        .values
        .get_mut(&dex)
        .unwrap()
        .fields
        .insert(key.clone(), Value::Reference(changed))
        .unwrap();
    assert!(e.installed_apk_paths(loader).is_err());
    assert!(e.enable_installed_jni_loading(loader).is_err());
    e.java_instances
        .values
        .get_mut(&dex)
        .unwrap()
        .fields
        .insert(key, original);
    assert_eq!(
        e.installed_apk_paths(loader).unwrap(),
        (APK, "/guest/private")
    );
    e.close_apk_dex(dex).unwrap();
    assert!(e.installed_apk_paths(loader).is_err());
}
