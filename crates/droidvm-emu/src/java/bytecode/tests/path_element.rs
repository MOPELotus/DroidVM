//! `DexPathList` has the same defining loader and package as both element types.
use super::*;
use crate::java::{file, instances, source::Source, tests::minimal_dex, values::Value};
use crate::Engine;

const RESOURCE: &str = "dalvik/system/DexPathList$Element";
const NATIVE: &str = "dalvik/system/DexPathList$NativeLibraryElement";
const FILE: &str = "Ljava/io/File;";

fn caller() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(188);
    dex[56..].fill(0);
    // Two external constructor references, sharing the (File)V prototype.
    for (table, count, offset) in [(0, 6u32, 112u32), (1, 4, 136), (2, 1, 152), (4, 2, 164)] {
        let pos = 56 + 8 * table;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "Ldalvik/system/DexPathList$Element;",
        "Ldalvik/system/DexPathList$NativeLibraryElement;",
        FILE,
        "V",
        "VL",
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
    for (slot, word) in dex[136..188].chunks_exact_mut(4).zip([
        1u32, 2, 3, 4, // types Element, NativeLibraryElement, File, void
        5, 3, 180, // proto VL, return void, arguments at 180
        0, 0, // method 0: Element.<init>
        1, 0, // method 1: NativeLibraryElement.<init>
        1, 2, // type_list with one File parameter and padding
    ]) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("path-elements.dex".into(), dex).unwrap()
}

fn path(e: &mut Engine, name: &str) -> u64 {
    let file = instances::allocate(e, "java/io/File", FILE).unwrap();
    let input = e.new_string(name).unwrap();
    file::initialize(e, file, input).unwrap();
    file
}

fn construct(
    e: &mut Engine,
    source: &Source,
    index: u16,
    file: u64,
    range: bool,
) -> Result<u64, Error> {
    // The last register holds the incoming File. Method and type indices coincide.
    let (receiver, opcode, args) = if range {
        (16, 0x0276, 16) // {v16 .. v17}
    } else {
        (2, 0x2070, 0x0032) // {v2, v3}
    };
    let mut m = ordinary(
        "(Ljava/io/File;)Ljava/lang/Object;",
        receiver + 2,
        1,
        &[
            0x22 | (receiver << 8),
            index,
            opcode,
            index,
            args,
            0x11 | (receiver << 8),
        ],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    let result = execute_static(
        "dalvik/system/DexPathList",
        &m,
        Some(source),
        &[Register::Reference(file)],
        Some(e),
    );
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(crate::jni::pending(e), None);
    let Returned::Reference(id) = result? else {
        panic!("expected a path element");
    };
    let obj = &e.java_instances.values[&id];
    let owner = [RESOURCE, NATIVE][index as usize];
    assert_eq!(obj.class, owner);
    assert_eq!(obj.construction, instances::Construction::Complete);
    assert!(obj.constructed_owners.contains("java/lang/Object"));
    assert!(obj.constructed_owners.contains(owner));
    let get = |name: &str, ty: &str| &obj.fields[&(owner.into(), name.into(), ty.into())];
    assert_eq!(get("path", FILE), &Value::Reference(file));
    assert_eq!(get("initialized", "Z"), &Value::Boolean(false));
    assert_eq!(
        get("urlHandler", "Llibcore/io/ClassPathURLStreamHandler;"),
        &Value::Reference(0)
    );
    Ok(id)
}

#[test]
fn resource_element_caches_the_directory_test_and_rejects_a_missing_file_argument() {
    let source = caller();
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    e.mount_read_only(b"/guest", [(b"archive".to_vec(), Arc::from([]))])
        .unwrap();
    for (name, expected) in [
        ("/guest", "TRUE"),
        ("/guest/archive", "FALSE"),
        ("/guest/missing", "FALSE"),
    ] {
        let file = path(&mut e, name);
        for range in [false, true] {
            let id = construct(&mut e, &source, 0, file, range).unwrap();
            let fields = &e.java_instances.values[&id].fields;
            assert_eq!(
                fields[&(
                    RESOURCE.into(),
                    "dexFile".into(),
                    "Ldalvik/system/DexFile;".into()
                )],
                Value::Reference(0)
            );
            let ty = "Ljava/lang/Boolean;";
            assert_eq!(
                fields[&(RESOURCE.into(), "pathIsDirectory".into(), ty.into())],
                e.java_methods.classes["java/lang/Boolean"].fields[&(expected.into(), ty.into())]
            );
        }
    }
    for range in [false, true] {
        let Err(Error::UncaughtJavaException { object }) = construct(&mut e, &source, 0, 0, range)
        else {
            panic!("Element(null) must throw");
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
    }
}

#[test]
fn native_library_element_retains_nullable_file_without_querying_the_guest_filesystem() {
    let source = caller();
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    // No namespace is mounted, so an accidental isDirectory call would fail.
    let outside = path(&mut e, "/unmodeled/lib");
    for file in [outside, 0] {
        for range in [false, true] {
            let id = construct(&mut e, &source, 1, file, range).unwrap();
            assert_eq!(
                e.java_instances.values[&id].fields
                    [&(NATIVE.into(), "zipDir".into(), "Ljava/lang/String;".into())],
                Value::Reference(0)
            );
        }
    }
}

#[test]
fn matching_package_name_alone_does_not_grant_element_access() {
    let mut e = Engine::new().unwrap();
    let source = caller();
    for index in [0, 1] {
        let m = ordinary("()V", 1, 0, &[0x22, index, 0x000e]);
        let result = execute_static(
            "dalvik/system/Example",
            &m,
            Some(&source),
            &[],
            Some(&mut e),
        );
        assert!(
            matches!(result,Err(Error::InvalidJavaObject(reason)) if reason=="inaccessible instance class")
        );
    }
}

fn zip_caller() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(180);
    dex[56..].fill(0);
    for (table, count, offset) in [(0, 6u32, 112u32), (1, 4, 136), (2, 1, 152), (4, 1, 164)] {
        let pos = 56 + 8 * table;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "Ldalvik/system/DexPathList$NativeLibraryElement;",
        FILE,
        "Ljava/lang/String;",
        "V",
        "VLL",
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
    for (slot, word) in dex[136..180].chunks_exact_mut(4).zip([
        1u32,
        2,
        3,
        4, // types NativeLibraryElement, File, String, void
        5,
        3,
        172, // proto VLL with type_list at 172
        0,
        0, // NativeLibraryElement.<init>(File, String)
        2,
        0x0002_0001, // two u16 parameter indices, File followed by String
    ]) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("native-zip-element.dex".into(), dex).unwrap()
}

#[test]
fn native_zip_element_keeps_empty_directory_but_rejects_null_without_a_message() {
    use crate::java::constructors::throwable;
    let source = zip_caller();
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    // Construction records the path and ZIP directory without opening the archive.
    let archive = path(&mut e, "/unmounted/base.apk");
    let nested = e.new_string("lib/arm64-v8a").unwrap();
    let empty = e.new_string("").unwrap();
    assert_ne!(empty, 0);
    for (receiver, opcode, args) in [
        (2, 0x3070, 0x0432), // invoke-direct {v2, v3, v4}
        (16, 0x0376, 16),    // invoke-direct/range {v16 .. v18}
    ] {
        let mut m = ordinary(
            "(Ljava/io/File;Ljava/lang/String;)Ljava/lang/Object;",
            receiver + 3,
            2,
            &[
                0x22 | (receiver << 8),
                0,
                opcode,
                0,
                args,
                0x11 | (receiver << 8),
            ],
        );
        m.code.as_mut().unwrap().outgoing = 3;
        for (file, dir) in [
            (archive, nested),
            (archive, empty),
            (0, nested),
            (archive, 0),
        ] {
            let result = execute_static(
                "dalvik/system/DexPathList",
                &m,
                Some(&source),
                &[Register::Reference(file), Register::Reference(dir)],
                Some(&mut e),
            );
            assert_eq!(e.java_methods.frames, Vec::new());
            assert_eq!(crate::jni::pending(&e), None);
            if dir == 0 {
                let Err(Error::UncaughtJavaException { object }) = result else {
                    panic!("null zipDir must throw");
                };
                assert_eq!(
                    e.java_instances.values[&object].class,
                    "java/lang/IllegalArgumentException"
                );
                assert_eq!(throwable::message(&mut e, object).unwrap(), 0);
                continue;
            }
            let Returned::Reference(id) = result.unwrap() else {
                panic!("expected native archive element");
            };
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.class, NATIVE);
            assert_eq!(obj.construction, instances::Construction::Complete);
            let get = |name: &str, ty: &str| &obj.fields[&(NATIVE.into(), name.into(), ty.into())];
            assert_eq!(get("path", FILE), &Value::Reference(file));
            assert_eq!(get("zipDir", "Ljava/lang/String;"), &Value::Reference(dir));
            assert_eq!(get("initialized", "Z"), &Value::Boolean(false));
            assert_eq!(
                get("urlHandler", "Llibcore/io/ClassPathURLStreamHandler;"),
                &Value::Reference(0)
            );
        }
    }
}

fn dex_element_caller() -> Source {
    let mut dex = minimal_dex();
    dex.resize(212, 0);
    dex[56..].fill(0);
    for (table, count, offset) in [(0, 7u32, 112u32), (1, 4, 140), (2, 2, 156), (4, 2, 180)] {
        let pos = 56 + 8 * table;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "Ldalvik/system/DexFile;",
        "Ldalvik/system/DexPathList$Element;",
        FILE,
        "V",
        "VL",
        "VLL",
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
    for (slot, word) in dex[140..212].chunks_exact_mut(4).zip([
        1u32,
        2,
        3,
        4, // types DexFile, Element, File, void
        5,
        3,
        196, // (DexFile)V
        6,
        3,
        204, // (DexFile, File)V
        1,
        0, // method@0 Element.<init> with proto@0
        0x0001_0001,
        0, // method@1 Element.<init> with proto@1
        1,
        0, // type_list: DexFile and padding
        2,
        0x0002_0000, // type_list: DexFile, File
    ]) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("dex-file-elements.dex".into(), dex).unwrap()
}

fn invoke_dex_element(
    e: &mut Engine,
    source: &Source,
    dex: u64,
    path: Option<u64>,
    range: bool,
) -> Result<u64, Error> {
    // None selects the one-argument overload. Some(0) passes an explicit null File.
    let (method, signature) = if path.is_some() {
        (
            1,
            "(Ldalvik/system/DexFile;Ljava/io/File;)Ljava/lang/Object;",
        )
    } else {
        (0, "(Ldalvik/system/DexFile;)Ljava/lang/Object;")
    };
    let (receiver, opcode, registers) = match (range, path.is_some()) {
        (false, false) => (2, 0x2070, 0x0032),
        (false, true) => (2, 0x3070, 0x0432),
        (true, false) => (16, 0x0276, 16),
        (true, true) => (16, 0x0376, 16),
    };
    let incoming = 1 + method;
    let mut m = ordinary(
        signature,
        receiver + 1 + incoming,
        incoming,
        &[
            0x22 | (receiver << 8),
            1,
            opcode,
            method,
            registers,
            0x11 | (receiver << 8),
        ],
    );
    m.code.as_mut().unwrap().outgoing = incoming + 1;
    let args = [
        Register::Reference(dex),
        Register::Reference(path.unwrap_or(0)),
    ];
    let result = execute_static(
        "dalvik/system/DexPathList",
        &m,
        Some(source),
        &args[..usize::from(incoming)],
        Some(e),
    );
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(crate::jni::pending(e), None);
    let Returned::Reference(id) = result? else {
        panic!("expected a DexPathList element");
    };
    Ok(id)
}

#[test]
fn both_direct_forms_of_dex_element_keep_references_and_require_at_least_one_input() {
    let source = dex_element_caller();
    let mut e = crate::java::dex_file::sample_engine();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    e.mount_read_only(b"/guest", [(b"base.apk".to_vec(), Arc::from([]))])
        .unwrap();
    let dex = e.open_apk_dex_without_oat("/guest/base.apk").unwrap();
    let dir = path(&mut e, "/guest");
    let apk = path(&mut e, "/guest/base.apk");
    for range in [false, true] {
        for (file, input, cached) in [
            (dex, None, None),
            (dex, Some(0), None),
            (dex, Some(apk), Some("FALSE")),
            (0, Some(dir), Some("TRUE")),
        ] {
            let id = invoke_dex_element(&mut e, &source, file, input, range).unwrap();
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.class, RESOURCE);
            assert_eq!(obj.construction, instances::Construction::Complete);
            assert!(obj.constructed_owners.contains("java/lang/Object"));
            assert!(obj.constructed_owners.contains(RESOURCE));
            let get =
                |name: &str, ty: &str| &obj.fields[&(RESOURCE.into(), name.into(), ty.into())];
            assert_eq!(
                get("dexFile", "Ldalvik/system/DexFile;"),
                &Value::Reference(file)
            );
            assert_eq!(get("path", FILE), &Value::Reference(input.unwrap_or(0)));
            let ty = "Ljava/lang/Boolean;";
            let expected = match cached {
                Some(name) => {
                    &e.java_methods.classes["java/lang/Boolean"].fields[&(name.into(), ty.into())]
                }
                None => &Value::Reference(0),
            };
            assert_eq!(get("pathIsDirectory", ty), expected);
        }
        for input in [None, Some(0)] {
            let Err(Error::UncaughtJavaException { object }) =
                invoke_dex_element(&mut e, &source, 0, input, range)
            else {
                panic!("constructing an element without DexFile or File must throw");
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
        }
    }
}
