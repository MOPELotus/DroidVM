//! Android 16 libcore `File(String)`, `getPath` and `getAbsolutePath`.
use super::{absolute, initialize, parent, path};
use crate::java::{
    classes,
    instances::{self, Construction},
    values::Value,
};
use crate::{strings, Engine, Error};

const FILE: &str = "java/io/File";
const STRING: &str = "Ljava/lang/String;";

fn configured(user_dir: &str) -> Engine {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties(user_dir, Some("/runtime"), None, None)
        .unwrap();
    classes::initialize_engine(&mut e, FILE, 1).unwrap();
    e
}

fn allocate(e: &mut Engine) -> u64 {
    instances::allocate(e, FILE, "Ljava/io/File;").unwrap()
}

fn assert_constructed(e: &Engine, id: u64, stored: u64, prefix: i32) {
    let object = &e.java_instances.values[&id];
    assert_eq!(object.class, FILE);
    assert_eq!(object.construction, Construction::Complete);
    assert!(object.constructed_owners.contains("java/lang/Object"));
    assert!(object.constructed_owners.contains(FILE));
    let field = |name: &str, ty: &str| &object.fields[&(FILE.into(), name.into(), ty.into())];
    assert_eq!(field("path", STRING), &Value::Reference(stored));
    assert_eq!(field("prefixLength", "I"), &Value::Int(prefix));
    // Path validation and the NIO view are both lazy.
    assert_eq!(
        field("status", "Ljava/io/File$PathStatus;"),
        &Value::Reference(0)
    );
    assert_eq!(
        field("filePath", "Ljava/nio/file/Path;"),
        &Value::Reference(0)
    );
}

#[test]
fn constructor_keeps_normalized_path_and_uses_the_provider_user_directory() {
    let mut e = configured("/guest");
    let Value::Reference(fs) =
        e.java_methods.classes[FILE].fields[&("fs".into(), "Ljava/io/FileSystem;".into())]
    else {
        panic!("expected a file system");
    };
    let user_dir = &e.java_instances.values[&fs].fields[&(
        "java/io/UnixFileSystem".into(),
        "userDir".into(),
        STRING.into(),
    )];
    let Value::Reference(directory) = *user_dir else {
        panic!("expected a user directory");
    };
    for (input, normalized, prefix, expected) in [
        ("/", "/", 1, "/"),
        ("//data///files/", "/data/files", 1, "/data/files"),
        ("child//folder/", "child/folder", 0, "/guest/child/folder"),
        ("./路径/../x", "./路径/../x", 0, "/guest/./路径/../x"),
        ("", "", 0, "/guest"),
        ("///", "", 0, "/guest"),
    ] {
        let id = allocate(&mut e);
        let original = e.new_string(input).unwrap();
        initialize(&mut e, id, original).unwrap();
        let stored = path(&e, id).unwrap();
        assert_eq!(stored == original, input == normalized);
        assert_eq!(
            strings::contents(&e, stored).unwrap().as_ref(),
            normalized.encode_utf16().collect::<Vec<_>>()
        );
        let resolved = absolute(&mut e, id).unwrap();
        assert_eq!(
            strings::contents(&e, resolved).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        if prefix != 0 {
            assert_eq!(resolved, stored);
        } else if normalized.is_empty() {
            assert_eq!(resolved, directory);
        }
        assert_eq!(path(&e, id).unwrap(), stored);
        assert_constructed(&e, id, stored, prefix);
    }
}

#[test]
fn root_directory_resolution_preserves_nul_and_unpaired_java_chars() {
    let mut e = configured("/");
    let id = allocate(&mut e);
    let input = e.new_utf16_string(&[0xd800, 0, 0xdc00]).unwrap();
    initialize(&mut e, id, input).unwrap();
    assert_eq!(path(&e, id).unwrap(), input);
    let resolved = absolute(&mut e, id).unwrap();
    assert_eq!(
        strings::contents(&e, resolved).unwrap().as_ref(),
        &[u16::from(b'/'), 0xd800, 0, 0xdc00]
    );
    assert_constructed(&e, id, input, 0);
}

#[test]
fn rejects_unfinished_receivers_and_does_not_replace_an_initialized_path() {
    let mut e = configured("/guest");
    let id = allocate(&mut e);
    assert!(path(&e, id).is_err());
    assert!(absolute(&mut e, id).is_err());
    let first = e.new_string("/original").unwrap();
    initialize(&mut e, id, first).unwrap();
    let replacement = e.new_string("replacement").unwrap();
    assert!(initialize(&mut e, id, replacement).is_err());
    assert_eq!(path(&e, id).unwrap(), first);
    assert_eq!(absolute(&mut e, id).unwrap(), first);
    assert_constructed(&e, id, first, 1);
}

#[test]
fn null_path_throws_a_no_message_exception_and_leaves_no_usable_file() {
    let mut e = configured("/guest");
    let id = allocate(&mut e);
    let Err(Error::UncaughtJavaException { object }) = initialize(&mut e, id, 0) else {
        panic!("expected a Java exception");
    };
    let exception = &e.java_instances.values[&object];
    assert_eq!(exception.class, "java/lang/NullPointerException");
    assert_eq!(exception.construction, Construction::Complete);
    assert_eq!(
        exception.fields[&(
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            STRING.into()
        )],
        Value::Reference(0)
    );
    assert_ne!(
        e.java_instances.values[&id].construction,
        Construction::Complete
    );
    assert!(path(&e, id).is_err());
    assert!(absolute(&mut e, id).is_err());
}

#[test]
fn string_parent_distinguishes_empty_from_root_and_preserves_child_identity() {
    use super::{initialize_pair, STRING_CHILD_CTOR};
    let mut e = configured("/guest");
    for (base, child, expected) in [
        (None, "local", "local"),
        (Some(""), "local", "local"),
        (Some("/"), "local", "/local"),
        (Some("//"), "local", "/local"),
        (Some("/a///b/"), "//c/", "/a/b/c"),
        (Some("a"), "/b", "a/b"),
        (Some("a/"), "", "a"),
        (Some("a/"), "../b", "a/../b"),
    ] {
        let id = allocate(&mut e);
        let parent = base.map_or(0, |s| e.new_string(s).unwrap());
        let input = e.new_string(child).unwrap();
        initialize_pair(&mut e, id, STRING_CHILD_CTOR, parent, input).unwrap();
        let stored = super::path(&e, id).unwrap();
        assert_eq!(
            String::from_utf16(&strings::contents(&e, stored).unwrap()).unwrap(),
            expected
        );
        if base.is_none_or(str::is_empty) {
            assert_eq!(stored, input);
        }
        assert_constructed(&e, id, stored, i32::from(expected.starts_with('/')));
    }
    let id = allocate(&mut e);
    assert!(matches!(
        initialize_pair(&mut e, id, STRING_CHILD_CTOR, 0, 0),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Failed
    );
}

#[test]
fn get_parent_returns_the_prefix_before_the_last_separator_or_null() {
    let mut e = configured("/guest");
    for (input, expected) in [
        (
            "/data/user/0/example.app/files",
            Some("/data/user/0/example.app"),
        ),
        ("/a/b", Some("/a")),
        ("/a", Some("/")),
        ("a/b", Some("a")),
        // A relative name without a separator has no parent.
        ("local", None),
        // The root itself has no parent: its only separator is the prefix.
        ("/", None),
    ] {
        let id = allocate(&mut e);
        let text = e.new_string(input).unwrap();
        initialize(&mut e, id, text).unwrap();
        let result = parent(&mut e, id).unwrap();
        match expected {
            Some(want) => {
                assert_ne!(result, 0, "{input} must have a parent");
                assert_eq!(
                    String::from_utf16(&strings::contents(&e, result).unwrap()).unwrap(),
                    want
                );
            }
            None => assert_eq!(result, 0, "{input} must have no parent"),
        }
    }
}

#[test]
fn total_space_uses_fragment_size_long_blocks_and_explicit_prefixes() {
    let mut e = configured("/");
    let stats = crate::FilesystemStatistics {
        magic: 0,
        block_size: 8192,
        blocks: 1_000_000,
        free_blocks: 0,
        available_blocks: 0,
        files: 0,
        free_files: 0,
        name_length: 255,
        fragment_size: 4096,
        flags: 0,
    };
    e.configure_filesystem_statistics("/data", stats).unwrap();
    e.configure_filesystem_statistics(
        "/data/large",
        crate::FilesystemStatistics {
            blocks: (1_u64 << 32) + 1,
            ..stats
        },
    )
    .unwrap();
    e.configure_filesystem_statistics(
        "/data/wrap",
        crate::FilesystemStatistics {
            blocks: u64::MAX,
            ..stats
        },
    )
    .unwrap();
    for (name, expected) in [
        ("/data", Some(4_096_000_000)),
        ("/data/large/file", Some(((1_u64 << 32) + 1) * 4096)),
        ("/data/wrap", Some(u64::MAX.wrapping_mul(4096))),
        ("/database", None),
        ("/missing", None),
    ] {
        let id = allocate(&mut e);
        let text = e.new_string(name).unwrap();
        initialize(&mut e, id, text).unwrap();
        let result = super::total_space(&e, id);
        if let Some(expected) = expected {
            assert_eq!(result.unwrap(), expected);
        } else {
            assert!(matches!(result, Err(Error::MissingFilesystemStatistics(_))));
        }
    }
}

#[test]
fn canonicalization_requires_a_known_root_and_stays_within_it() {
    let mut e = configured("/guest");
    e.mount_writable(b"/guest/cache").unwrap();
    for input in [
        "/guest/cache2",
        "/guest/cache/../cache",
        "/proc/self/fd/1",
        "/tmp",
    ] {
        let id = allocate(&mut e);
        let raw = e.new_string(input).unwrap();
        initialize(&mut e, id, raw).unwrap();
        assert!(matches!(
            super::canonical::path(&mut e, id),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}

#[test]
fn canonical_root_needs_no_mount_and_does_not_expose_descendants() {
    let mut e = configured("/guest");
    {
        let raw = "/";
        let id = allocate(&mut e);
        let text = e.new_string(raw).unwrap();
        initialize(&mut e, id, text).unwrap();
        let path = super::canonical::path(&mut e, id).unwrap();
        assert_eq!(crate::strings::contents(&e, path).unwrap().as_ref(), &[47]);
    }
    // In libcore a repeated slash alone normalizes to the empty path,
    // which resolves against the unmounted guest working directory.
    for raw in ["///", "/not-mounted"] {
        let id = allocate(&mut e);
        let text = e.new_string(raw).unwrap();
        initialize(&mut e, id, text).unwrap();
        assert!(matches!(
            super::canonical::path(&mut e, id),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}
