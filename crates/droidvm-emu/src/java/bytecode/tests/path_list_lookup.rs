//! Synthetic DEX calls to `DexPathList.findLibrary(String)` on an installed path list.
use super::*;
use crate::java::{bootstrap::concurrent_map, dex_file, source::Source, tests::minimal_dex};
use crate::{java_properties::fixture_plan, jni, strings, Engine};

const APK: &str = "/app/base.apk";

fn caller() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(164);
    dex[56..].fill(0);
    for (slot, value) in dex[56..96].chunks_exact_mut(4).zip([
        4u32, 112, // strings
        2, 128, // types
        1, 136, // prototype
        0, 0, // fields
        1, 148, // method
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (i, text) in [
        "LL",
        "Ldalvik/system/DexPathList;",
        "Ljava/lang/String;",
        "findLibrary",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + 4 * i..116 + 4 * i].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    for (slot, value) in dex[128..164].chunks_exact_mut(4).zip([
        1u32, 2, // DexPathList, String
        0, 1, 156, // (String)String
        0, 3, // method@0: DexPathList.findLibrary
        1, 1, // one String parameter and padding
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    let len = dex.len() as u32;
    dex[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("path-list-lookup.dex".into(), dex).unwrap()
}

fn fixture() -> (Engine, u64, u64) {
    let mut e = concurrent_map::tests::fixture();
    e.java_methods.archive = dex_file::sample_engine().java_methods.archive;
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(fixture_plan(&[])).unwrap();
    e.mount_apk_snapshot(APK).unwrap();
    e.mount_read_only(b"/app/lib", [(b"libshared.so".to_vec(), Arc::from([]))])
        .unwrap();
    e.mount_read_only(
        b"/lib",
        [
            (b"libshared.so".to_vec(), Arc::from([])),
            (b"libsystem.so".to_vec(), Arc::from([])),
        ],
    )
    .unwrap();
    let loader = e.boot_class_loader().unwrap();
    let (list, dex) = e
        .open_installed_dex_path_list_without_oat(loader, APK, Some("/app/lib"))
        .unwrap();
    (e, list, dex)
}

fn find(e: &mut Engine, source: &Source, list: u64, name: u64, range: bool) -> Result<u64, Error> {
    let (registers, opcode, args) = if range {
        (18, 0x0274, 16) // {v16 .. v17}
    } else {
        (3, 0x206e, 0x21) // {v1, v2}
    };
    let mut m = ordinary(
        "(Ldalvik/system/DexPathList;Ljava/lang/String;)Ljava/lang/String;",
        registers,
        2,
        &[opcode, 0, args, 0x000c, 0x0011],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    let result = execute_static(
        "dalvik/system/BaseDexClassLoader",
        &m,
        Some(source),
        &[Register::Reference(list), Register::Reference(name)],
        Some(e),
    );
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(jni::pending(e), None);
    assert!(e.descriptors.get(3).is_none());
    let Returned::Reference(id) = result? else {
        panic!("expected a library path reference");
    };
    Ok(id)
}

#[test]
fn virtual_and_range_calls_map_names_and_search_application_before_system_paths() {
    let (mut e, list, dex) = fixture();
    let source = caller();
    for range in [false, true] {
        for (name, expected) in [
            ("shared", Some("/app/lib/libshared.so")),
            ("system", Some("/lib/libsystem.so")),
            ("absent", None),
            ("libshared.so", None),
        ] {
            let arg = e.new_string(name).unwrap();
            let result = find(&mut e, &source, list, arg, range).unwrap();
            if let Some(path) = expected {
                assert_eq!(
                    strings::contents(&e, result).unwrap().as_ref(),
                    path.encode_utf16().collect::<Vec<_>>()
                );
            } else {
                assert_eq!(result, 0);
            }
        }
    }
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn mapping_exceptions_propagate_to_the_managed_caller() {
    let (mut e, list, dex) = fixture();
    let source = caller();
    let long = e.new_string(&"x".repeat(241)).unwrap();
    for range in [false, true] {
        for (arg, expected) in [
            (0, "java/lang/NullPointerException"),
            (long, "java/lang/IllegalArgumentException"),
        ] {
            let Err(Error::UncaughtJavaException { object }) =
                find(&mut e, &source, list, arg, range)
            else {
                panic!("expected {expected}");
            };
            assert_eq!(e.java_instances.values[&object].class, expected);
        }
    }
    e.close_apk_dex(dex).unwrap();
}
