//! Android 16 DexPathList.java:312–332,496–515. Pass the local List handle
//! returned by splitPaths straight to makePathElements through guest JNI.
use super::file_jni_tests::call;
use crate::java::{array_list, arrays, file, instances::Construction, values::Value};
use crate::{jni, strings, Engine, Error};
use std::sync::Arc;

const ELEMENT: &str = "dalvik/system/DexPathList$NativeLibraryElement";
const ARRAY: &str = "[Ldalvik/system/DexPathList$NativeLibraryElement;";

struct Ids {
    class: u64,
    split: u64,
    make: u64,
}

fn fixture() -> (Engine, Ids) {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    e.mount_read_only(b"/guest", [(b"archive.apk".to_vec(), Arc::from([]))])
        .unwrap();
    jni::install_jvm(&mut e).unwrap();
    let mirror = e.intern_class("dalvik/system/DexPathList").unwrap();
    let class = call(&mut e, 21, &[mirror]);
    let mut lookup = |name: &str, descriptor: &str| {
        let [n, d] = [name, descriptor].map(|s| {
            let addr = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
            e.write(addr, format!("{s}\0").as_bytes()).unwrap();
            addr
        });
        let id = call(&mut e, 113, &[class, n, d]);
        assert_eq!(jni::pending(&e), None);
        assert_ne!(id, 0);
        assert_eq!(call(&mut e, 113, &[class, n, d]), id);
        id
    };
    let split = lookup("splitPaths", "(Ljava/lang/String;Z)Ljava/util/List;");
    let make = lookup("makePathElements", &format!("(Ljava/util/List;){ARRAY}"));
    assert_ne!(split, make);
    (e, Ids { class, split, make })
}

// Unlike the infallible fixture helper, retain host errors for unmodeled paths.
fn invoke(
    e: &mut Engine,
    ids: &Ids,
    variant: u32,
    method: u64,
    args: &[u64],
) -> Result<u64, Error> {
    let env = jni::install_env(e)?.0;
    e.set_ret(env)?;
    e.uc.reg_write(crate::reg_x(1), ids.class)?;
    e.uc.reg_write(crate::reg_x(2), method)?;
    if variant == 0 {
        for (i, &arg) in args.iter().enumerate() {
            e.uc.reg_write(crate::reg_x(3 + i as u32), arg)?;
        }
    } else {
        // A stack-only va_list and a jvalue array both carry one word per argument.
        let words = e.alloc_data(8 * args.len() as u64, 16)?;
        for (i, &arg) in args.iter().enumerate() {
            e.write_u64(words + 8 * i as u64, arg)?;
        }
        let arg = if variant == 1 {
            let list = e.alloc_data(32, 16)?;
            e.write(list, &[0; 32])?;
            e.write_u64(list, words)?;
            list
        } else {
            words
        };
        e.uc.reg_write(crate::reg_x(3), arg)?;
    }
    jni::guest_call(e, 114 + variant)?;
    e.reg(0)
}

fn split(
    e: &mut Engine,
    ids: &Ids,
    variant: u32,
    input: Option<&str>,
    dirs: bool,
) -> Result<u64, Error> {
    let arg = if let Some(s) = input {
        let raw = e.new_string(s)?;
        call(e, 25, &[raw])
    } else {
        0
    };
    invoke(e, ids, variant, ids.split, &[arg, u64::from(dirs)])
}

fn local(e: &mut Engine, handle: u64) -> u64 {
    assert_eq!(jni::pending(e), None);
    assert_eq!(call(e, 232, &[handle]), 1);
    jni::resolve_reference(e, handle).unwrap()
}

fn text(e: &Engine, string: u64) -> String {
    String::from_utf16(&strings::contents(e, string).unwrap()).unwrap()
}

fn files(e: &mut Engine, list: u64, expected: &[&str]) -> Vec<u64> {
    let id = local(e, list);
    let files = array_list::contents(e, id).unwrap();
    let paths: Vec<_> = files
        .iter()
        .map(|&f| text(e, file::path(e, f).unwrap()))
        .collect();
    assert_eq!(paths, expected);
    files
}

fn make(e: &mut Engine, ids: &Ids, variant: u32, list: u64) -> Vec<(u64, Option<String>)> {
    let handle = invoke(e, ids, variant, ids.make, &[list]).unwrap();
    let array = local(e, handle);
    assert_eq!(arrays::descriptor(e, array), Some(ARRAY));
    (0..arrays::length(e, array).unwrap())
        .map(|i| {
            let id = arrays::get_reference(e, array, i as i32).unwrap();
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.class, ELEMENT);
            assert_eq!(instance.construction, Construction::Complete);
            let read = |name: &str, ty: &str| {
                let Value::Reference(value) =
                    instance.fields[&(ELEMENT.into(), name.into(), ty.into())]
                else {
                    panic!("expected path element reference");
                };
                value
            };
            let path = read("path", "Ljava/io/File;");
            let dir = read("zipDir", "Ljava/lang/String;");
            (path, (dir != 0).then(|| text(e, dir)))
        })
        .collect()
}

#[test]
fn null_empty_and_separator_only_search_paths_have_distinct_split_results() {
    let (mut e, ids) = fixture();
    for (input, expected) in [
        (None, &[][..]),
        (Some(""), &[""][..]),
        (Some(":"), &[][..]),
        (Some(":::"), &[][..]),
    ] {
        for dirs in [false, true] {
            let list = split(&mut e, &ids, 0, input, dirs).unwrap();
            files(&mut e, list, if dirs { &[] } else { expected });
            assert_eq!(make(&mut e, &ids, 0, list), Vec::new());
        }
    }
}

#[test]
fn directory_filtering_keeps_duplicate_identity_and_order_across_all_jni_forms() {
    let (mut e, ids) = fixture();
    let input = Some(":/guest::/guest/archive.apk:/guest/missing:/guest::");
    for variant in 0..3 {
        let list = split(&mut e, &ids, variant, input, false).unwrap();
        let all = files(
            &mut e,
            list,
            &[
                "",
                "/guest",
                "",
                "/guest/archive.apk",
                "/guest/missing",
                "/guest",
            ],
        );
        assert_ne!(all[1], all[5]);
        assert_eq!(
            make(&mut e, &ids, variant, list),
            [(all[1], None), (all[5], None)]
        );

        let list = split(&mut e, &ids, variant, input, true).unwrap();
        let dirs = files(&mut e, list, &["/guest", "/guest"]);
        assert_ne!(dirs[0], dirs[1]);
        assert_eq!(
            make(&mut e, &ids, variant, list),
            [(dirs[0], None), (dirs[1], None)]
        );
    }
}

#[test]
fn zip_entries_split_only_once_and_do_not_require_opening_the_archive() {
    let (mut e, ids) = fixture();
    let input =
        "/guest/archive.apk!/lib!/nested:/guest/archive.apk:/guest:/outside.apk!/lib/arm64-v8a";
    let list = split(&mut e, &ids, 0, Some(input), false).unwrap();
    let original = files(
        &mut e,
        list,
        &[
            "/guest/archive.apk!/lib!/nested",
            "/guest/archive.apk",
            "/guest",
            "/outside.apk!/lib/arm64-v8a",
        ],
    );
    let entries = make(&mut e, &ids, 0, list);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1], (original[2], None));
    for (pos, source, path, dir) in [
        (0, 0, "/guest/archive.apk", "lib!/nested"),
        (2, 3, "/outside.apk", "lib/arm64-v8a"),
    ] {
        let (archive, zip_dir) = &entries[pos];
        assert_ne!(*archive, original[source]);
        assert_eq!(text(&e, file::path(&e, *archive).unwrap()), path);
        assert_eq!(zip_dir.as_deref(), Some(dir));
    }
}

#[test]
fn unmodeled_directory_checks_propagate_host_errors_while_null_lists_raise_guest_exceptions() {
    let (mut e, ids) = fixture();
    let input = Some("/guest:/outside/lib");
    assert!(matches!(
        split(&mut e, &ids, 0, input, true),
        Err(Error::UnsupportedImport(_))
    ));
    assert_eq!(jni::pending(&e), None);
    let list = split(&mut e, &ids, 0, input, false).unwrap();
    files(&mut e, list, &["/guest", "/outside/lib"]);
    assert!(matches!(
        invoke(&mut e, &ids, 0, ids.make, &[list]),
        Err(Error::UnsupportedImport(_))
    ));
    assert_eq!(jni::pending(&e), None);
    assert_eq!(invoke(&mut e, &ids, 0, ids.make, &[0]).unwrap(), 0);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/NullPointerException")
    );
    call(&mut e, 17, &[]);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn file_normalization_precedes_zip_detection() {
    let (mut e, ids) = fixture();
    let input = Some("/guest/archive.apk!/:/guest//archive.apk!//lib//arm64/");
    let list = split(&mut e, &ids, 0, input, false).unwrap();
    files(
        &mut e,
        list,
        &["/guest/archive.apk!", "/guest/archive.apk!/lib/arm64"],
    );
    let result = make(&mut e, &ids, 0, list);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].1.as_deref(), Some("lib/arm64"));
}

#[test]
fn directory_search_opens_and_closes_candidates_without_caching_a_miss() {
    use super::file_jni_tests::{argument, method};
    let (mut e, ids) = fixture();
    let list = split(
        &mut e,
        &ids,
        0,
        Some("/guest:/guest/archive.apk!/lib"),
        false,
    )
    .unwrap();
    let result = invoke(&mut e, &ids, 0, ids.make, &[list]).unwrap();
    let array = local(&mut e, result);
    let id = arrays::get_reference(&e, array, 0).unwrap();
    let zip = arrays::get_reference(&e, array, 1).unwrap();
    let receiver = call(&mut e, 25, &[id]);
    let class = e.intern_class(ELEMENT).unwrap();
    let lookup = method(
        &mut e,
        class,
        "findNativeLibrary",
        "(Ljava/lang/String;)Ljava/lang/String;",
    );
    let ready = (ELEMENT.into(), "initialized".into(), "Z".into());
    assert_eq!(
        e.java_instances.values[&id].fields[&ready],
        Value::Boolean(false)
    );
    let missing = e.new_string("missing").unwrap();
    assert_eq!(call(&mut e, 34, &[receiver, lookup, missing]), 0);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(
        e.java_instances.values[&id].fields[&ready],
        Value::Boolean(true)
    );
    let real = e.new_string("archive.apk").unwrap();
    for variant in 0..3 {
        let arg = argument(&mut e, variant, real);
        let path = call(&mut e, 34 + variant, &[receiver, lookup, arg]);
        let raw = local(&mut e, path);
        assert_eq!(text(&e, raw), "/guest/archive.apk");
        assert!(e.descriptors.get(3).is_none());
    }
    assert!(matches!(
        crate::java::dex_path::lookup::find(&mut e, zip, real),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(
        e.java_instances.values[&zip].fields[&ready],
        Value::Boolean(false)
    );
    assert_eq!(call(&mut e, 34, &[receiver, lookup, 0]), 0);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/NullPointerException")
    );
}

#[test]
fn find_library_prefers_app_directories_then_falls_back_to_the_system_path() {
    use super::file_jni_tests::{argument, method, string};
    use crate::java::{bootstrap::concurrent_map, dex_file};
    const APK: &str = "/app/base.apk";
    const OWNER: &str = "dalvik/system/DexPathList";

    let mut e = concurrent_map::tests::fixture();
    e.java_methods.archive = dex_file::sample_engine().java_methods.archive;
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    e.mount_apk_snapshot(APK).unwrap();
    e.mount_read_only(b"/app/lib", [(b"libshared.so".to_vec(), Arc::from([]))])
        .unwrap();
    e.mount_read_only(
        b"/lib",
        [
            (b"libshared.so".to_vec(), Arc::from([])),
            (b"libsystemonly.so".to_vec(), Arc::from([])),
        ],
    )
    .unwrap();
    let loader = e.boot_class_loader().unwrap();
    let (list, dex) = e
        .open_installed_dex_path_list_without_oat(loader, APK, Some("/app/lib"))
        .unwrap();
    let receiver = call(&mut e, 25, &[list]);
    let class = e.intern_class(OWNER).unwrap();
    let lookup = method(
        &mut e,
        class,
        "findLibrary",
        "(Ljava/lang/String;)Ljava/lang/String;",
    );
    let Value::Reference(paths) = e.java_instances.values[&list].fields[&(
        OWNER.into(),
        "nativeLibraryPathElements".into(),
        ARRAY.into(),
    )] else {
        panic!("expected native library search elements");
    };
    let [app, system] = [0, 1].map(|i| arrays::get_reference(&e, paths, i).unwrap());
    let ready = (ELEMENT.into(), "initialized".into(), "Z".into());

    for (name, expected) in [
        ("shared", Some("/app/lib/libshared.so")),
        ("systemonly", Some("/lib/libsystemonly.so")),
        ("absent", None),
    ] {
        let raw = e.new_string(name).unwrap();
        let key = call(&mut e, 25, &[raw]);
        for variant in 0..3 {
            let arg = argument(&mut e, variant, key);
            let result = call(&mut e, 34 + variant, &[receiver, lookup, arg]);
            assert_eq!(jni::pending(&e), None);
            if let Some(path) = expected {
                assert_eq!(string(&mut e, result), path);
                call(&mut e, 23, &[result]);
            } else {
                assert_eq!(result, 0);
            }
        }
        // A successful app lookup must not even initialize the system element.
        assert_eq!(
            e.java_instances.values[&app].fields[&ready],
            Value::Boolean(true)
        );
        assert_eq!(
            e.java_instances.values[&system].fields[&ready],
            Value::Boolean(name != "shared")
        );
    }
    e.close_apk_dex(dex).unwrap();
}
