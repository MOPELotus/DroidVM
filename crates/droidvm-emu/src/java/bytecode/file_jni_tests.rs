// Android 16 File.java:286,519,553. Exercise JNI method lookup, constructor
// dispatch and reference translation instead of invoking the File helpers.
use crate::java::instances::Construction;
use crate::{jni, strings, Engine};

pub(super) fn call(e: &mut Engine, slot: u32, args: &[u64]) -> u64 {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    for (i, &arg) in args.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32 + 1), arg).unwrap();
    }
    jni::guest_call(e, slot).unwrap();
    e.reg(0).unwrap()
}

pub(super) fn method(e: &mut Engine, class: u64, name: &str, descriptor: &str) -> u64 {
    let [method, signature] = [name, descriptor].map(|text| {
        let s = format!("{text}\0");
        let addr = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(addr, s.as_bytes()).unwrap();
        addr
    });
    let args = [class, method, signature];
    let id = call(e, 33, &args);
    assert_eq!(jni::pending(e), None);
    assert_ne!(id, 0, "{name}{descriptor}");
    assert_eq!(call(e, 33, &args), id);
    id
}

struct FileIds {
    class: u64,
    init: u64,
    path: u64,
    absolute: u64,
}

fn fixture() -> (Engine, FileIds) {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    jni::install_jvm(&mut e).unwrap();
    let mirror = e.intern_class("java/io/File").unwrap();
    let class = call(&mut e, 21, &[mirror]); // NewGlobalRef
    let ids = FileIds {
        class,
        init: method(&mut e, class, "<init>", "(Ljava/lang/String;)V"),
        path: method(&mut e, class, "getPath", "()Ljava/lang/String;"),
        absolute: method(&mut e, class, "getAbsolutePath", "()Ljava/lang/String;"),
    };
    assert_ne!(ids.path, ids.absolute);
    (e, ids)
}

// A one-element jvalue array can also supply the stack word of an AAPCS64 va_list.
pub(super) fn argument(e: &mut Engine, variant: u32, value: u64) -> u64 {
    if variant == 0 {
        return value;
    }
    let word = e.alloc_data(8, 16).unwrap();
    e.write_u64(word, value).unwrap();
    if variant == 2 {
        return word;
    }
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, word).unwrap();
    list
}

pub(super) fn string(e: &mut Engine, handle: u64) -> String {
    assert_eq!(call(e, 232, &[handle]), 1); // local reference
    let object = jni::resolve_reference(e, handle).unwrap();
    String::from_utf16(&strings::contents(e, object).unwrap()).unwrap()
}

#[test]
fn new_file_returns_normalized_and_resolved_paths_through_guest_references() {
    let (mut e, ids) = fixture();
    for (variant, input, expected, absolute) in [
        (0, "缓存//./x/", "缓存/./x", "/guest/缓存/./x"),
        (1, "/tmp/../child", "/tmp/../child", "/tmp/../child"),
        (2, "", "", "/guest"),
    ] {
        let raw = e.new_string(input).unwrap();
        let local = call(&mut e, 25, &[raw]);
        let arg = argument(&mut e, variant, local);
        let file = call(&mut e, 28 + variant, &[ids.class, ids.init, arg]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(call(&mut e, 232, &[file]), 1);
        call(&mut e, 23, &[local]);
        let path = call(&mut e, 34 + variant, &[file, ids.path, 0]);
        let resolved = call(&mut e, 34 + variant, &[file, ids.absolute, 0]);
        assert_eq!(string(&mut e, path), expected);
        assert_eq!(string(&mut e, resolved), absolute);
        assert_eq!(
            call(&mut e, 24, &[path, resolved]),
            u64::from(input.starts_with('/'))
        );
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn allocated_file_constructor_uses_the_supplied_receiver_and_fourth_argument() {
    let (mut e, ids) = fixture();
    let raw = e.new_string("relative/path").unwrap();
    let original = call(&mut e, 21, &[raw]);
    for variant in 0..=2 {
        let file = call(&mut e, 27, &[ids.class]);
        let object = jni::resolve_reference(&e, file).unwrap();
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Allocated
        );
        let arg = argument(&mut e, variant, original);
        call(&mut e, 91 + variant, &[file, ids.class, ids.init, arg]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Complete
        );
        let path = call(&mut e, 34, &[file, ids.path]);
        assert_eq!(call(&mut e, 24, &[path, original]), 1);
        let resolved = call(&mut e, 64 + variant, &[file, ids.class, ids.absolute, 0]);
        assert_eq!(string(&mut e, resolved), "/guest/relative/path");
    }
}

fn check_null_path(e: &mut Engine) {
    assert_eq!(call(e, 228, &[]), 1);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/NullPointerException")
    );
    let exception = call(e, 15, &[]);
    assert_ne!(exception, 0);
    let identity = jni::resolve_reference(e, exception).unwrap();
    assert_eq!(jni::pending(e), Some(identity));
    call(e, 17, &[]);
    assert_eq!(call(e, 228, &[]), 0);
    assert_eq!(jni::resolve_reference(e, exception).unwrap(), identity);
    call(e, 23, &[exception]);
}

#[test]
fn null_path_sets_pending_exception_for_both_jni_construction_paths() {
    let (mut e, ids) = fixture();
    for variant in 0..=2 {
        let arg = argument(&mut e, variant, 0);
        assert_eq!(call(&mut e, 28 + variant, &[ids.class, ids.init, arg]), 0);
        check_null_path(&mut e);
        let file = call(&mut e, 27, &[ids.class]);
        let object = jni::resolve_reference(&e, file).unwrap();
        call(&mut e, 91 + variant, &[file, ids.class, ids.init, arg]);
        check_null_path(&mut e);
        assert_eq!(jni::resolve_reference(&e, file).unwrap(), object);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Failed
        );
    }
}

#[test]
fn access_methods_use_boolean_slots_and_guest_permissions() {
    let (mut e, ids) = fixture();
    e.mount_read_only(b"/guest", [(b"file".to_vec(), std::sync::Arc::from([]))])
        .unwrap();
    let methods = [
        "exists",
        "canRead",
        "canWrite",
        "canExecute",
        "isDirectory",
        "isFile",
    ]
    .map(|name| method(&mut e, ids.class, name, "()Z"));
    for (name, expected) in [
        ("/guest", [1, 1, 0, 1, 1, 0]),
        ("/guest/file", [1, 1, 0, 0, 0, 1]),
        ("/proc/self/status", [1, 1, 0, 0, 0, 1]),
        ("/guest/missing", [0; 6]),
        ("/dev/null", [1, 1, 1, 0, 0, 0]),
        ("", [0; 6]),
        ("/bad\0name", [0; 6]),
    ] {
        let input = e.new_string(name).unwrap();
        let file = call(&mut e, 28, &[ids.class, ids.init, input]);
        for variant in 0..3 {
            for (method, result) in methods.into_iter().zip(expected) {
                assert_eq!(call(&mut e, 37 + variant, &[file, method, 0]), result);
                assert_eq!(jni::pending(&e), None);
            }
        }
    }
}

#[test]
fn map_library_name_preserves_utf16_units_and_checks_the_native_length_limit() {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    let mirror = e.intern_class("java/lang/System").unwrap();
    let class = call(&mut e, 21, &[mirror]);
    let [name, sig] = ["mapLibraryName", "(Ljava/lang/String;)Ljava/lang/String;"].map(|s| {
        let addr = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
        e.write(addr, format!("{s}\0").as_bytes()).unwrap();
        addr
    });
    let method = call(&mut e, 113, &[class, name, sig]);
    assert_ne!(method, 0);
    for variant in 0..3 {
        for input in [
            vec![],
            vec![47, 0, 0xd800],
            vec![0x4e2d; 240],
            "payout".encode_utf16().collect(),
        ] {
            let raw = strings::create(&mut e, &input).unwrap();
            let local = call(&mut e, 25, &[raw]);
            let arg = argument(&mut e, variant, local);
            let result = call(&mut e, 114 + variant, &[class, method, arg]);
            let id = jni::resolve_reference(&e, result).unwrap();
            let expected: Vec<_> = "lib"
                .encode_utf16()
                .chain(input)
                .chain(".so".encode_utf16())
                .collect();
            assert_eq!(strings::contents(&e, id).unwrap().as_ref(), expected);
        }
    }
    let long = strings::create(&mut e, &[0x4e2d; 241]).unwrap();
    let local = call(&mut e, 25, &[long]);
    for (arg, ty) in [
        (local, "java/lang/IllegalArgumentException"),
        (0, "java/lang/NullPointerException"),
    ] {
        assert_eq!(call(&mut e, 114, &[class, method, arg]), 0);
        assert_eq!(e.pending_exception_class(), Some(ty));
        call(&mut e, 17, &[]);
    }
}

#[test]
fn path_elements_use_distinct_directory_and_null_semantics() {
    use crate::java::{boxed::BOOLEAN, constructors::throwable, values::Value};
    let (mut e, ids) = fixture();
    e.mount_read_only(b"/guest", [(b"archive".to_vec(), std::sync::Arc::from([]))])
        .unwrap();
    let resource = "dalvik/system/DexPathList$Element";
    let native = "dalvik/system/DexPathList$NativeLibraryElement";
    let [(rc, ri), (nc, ni)] = [resource, native].map(|name| {
        let class = e.intern_class(name).unwrap();
        let init = method(&mut e, class, "<init>", "(Ljava/io/File;)V");
        (class, init)
    });
    for (path, expected) in [
        ("/guest", "TRUE"),
        ("/guest/archive", "FALSE"),
        ("/guest/missing", "FALSE"),
    ] {
        let input = e.new_string(path).unwrap();
        let file = call(&mut e, 28, &[ids.class, ids.init, input]);
        let raw = jni::resolve_reference(&e, file).unwrap();
        for variant in 0..3 {
            let arg = argument(&mut e, variant, file);
            let element = call(&mut e, 28 + variant, &[rc, ri, arg]);
            assert_eq!(jni::pending(&e), None);
            let id = jni::resolve_reference(&e, element).unwrap();
            let fields = &e.java_instances.values[&id].fields;
            let field = |name: &str, ty: &str| &fields[&(resource.into(), name.into(), ty.into())];
            assert_eq!(field("path", "Ljava/io/File;"), &Value::Reference(raw));
            assert_eq!(
                field("dexFile", "Ldalvik/system/DexFile;"),
                &Value::Reference(0)
            );
            assert_eq!(field("initialized", "Z"), &Value::Boolean(false));
            assert_eq!(
                field("pathIsDirectory", "Ljava/lang/Boolean;"),
                &e.java_methods.classes[BOOLEAN].fields
                    [&(expected.into(), "Ljava/lang/Boolean;".into())]
            );
        }
    }
    let input = e.new_string("/unmodeled").unwrap();
    let outside = call(&mut e, 28, &[ids.class, ids.init, input]);
    for path in [outside, 0] {
        let element = call(&mut e, 28, &[nc, ni, path]);
        assert_eq!(jni::pending(&e), None);
        let id = jni::resolve_reference(&e, element).unwrap();
        let fields = &e.java_instances.values[&id].fields;
        assert_eq!(
            fields[&(native.into(), "path".into(), "Ljava/io/File;".into())],
            Value::Reference(jni::resolve_reference(&e, path).unwrap())
        );
        assert_eq!(
            fields[&(native.into(), "zipDir".into(), "Ljava/lang/String;".into())],
            Value::Reference(0)
        );
    }
    assert_eq!(call(&mut e, 28, &[rc, ri, 0]), 0);
    let object = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    let message = throwable::message(&mut e, object).unwrap();
    assert_eq!(
        strings::contents(&e, message).unwrap().as_ref(),
        "Either dexFile or path must be non-null"
            .encode_utf16()
            .collect::<Vec<_>>()
    );
}

#[test]
fn native_archive_constructor_stores_both_inputs_before_checking_the_suffix() {
    use crate::java::{constructors::throwable, values::Value};
    let (mut e, ids) = fixture();
    let name = "dalvik/system/DexPathList$NativeLibraryElement";
    let class = e.intern_class(name).unwrap();
    let init = method(
        &mut e,
        class,
        "<init>",
        "(Ljava/io/File;Ljava/lang/String;)V",
    );
    let input = e.new_string("/unknown/archive.jar").unwrap();
    let file = call(&mut e, 28, &[ids.class, ids.init, input]);
    let raw = jni::resolve_reference(&e, file).unwrap();
    let path = (name.into(), "path".into(), "Ljava/io/File;".into());
    let suffix = (name.into(), "zipDir".into(), "Ljava/lang/String;".into());
    for text in ["", "lib/arm64-v8a", "lib!/nested"] {
        let dir = e.new_string(text).unwrap();
        let local = call(&mut e, 25, &[dir]);
        for archive in [file, 0] {
            let el = call(&mut e, 28, &[class, init, archive, local]);
            assert_eq!(jni::pending(&e), None);
            let id = jni::resolve_reference(&e, el).unwrap();
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, Construction::Complete);
            assert_eq!(
                obj.fields[&path],
                Value::Reference(if archive == 0 { 0 } else { raw })
            );
            assert_eq!(obj.fields[&suffix], Value::Reference(dir));
        }
    }
    let el = call(&mut e, 27, &[class]);
    let id = jni::resolve_reference(&e, el).unwrap();
    call(&mut e, 91, &[el, class, init, file, 0]);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/IllegalArgumentException")
    );
    let ex = jni::pending(&e).unwrap();
    call(&mut e, 17, &[]);
    assert_eq!(throwable::message(&mut e, ex).unwrap(), 0);
    let obj = &e.java_instances.values[&id];
    assert_eq!(obj.construction, Construction::Failed);
    assert_eq!(obj.fields[&path], Value::Reference(raw));
    assert_eq!(obj.fields[&suffix], Value::Reference(0));
    assert!(obj.constructed_owners.contains("java/lang/Object"));
    assert!(!obj.constructed_owners.contains(name));
    let count = |e: &Engine| {
        e.java_instances
            .values
            .values()
            .filter(|o| o.class == name)
            .count()
    };
    let before = count(&e);
    assert_eq!(call(&mut e, 28, &[class, init, file, 0]), 0);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/IllegalArgumentException")
    );
    assert_eq!(count(&e), before);
}

#[test]
fn child_constructor_resolves_normalized_names_against_nullable_parents() {
    use crate::java::values::Value;
    let (mut e, ids) = fixture();
    let ctor = method(
        &mut e,
        ids.class,
        "<init>",
        "(Ljava/io/File;Ljava/lang/String;)V",
    );
    for (parent, child, expected) in [
        (None, "lib//nested/", "lib/nested"),
        (Some(""), "lib", "/lib"),
        (Some("/"), "/lib", "/lib"),
        (Some("/guest"), "//lib/", "/guest/lib"),
        (Some("folder"), "/lib", "folder/lib"),
        (Some("/guest/"), "/", "/guest"),
        (Some("base"), "", "base"),
        (Some("/guest"), "../child", "/guest/../child"),
    ] {
        let dir = parent.map_or(0, |path| {
            let input = e.new_string(path).unwrap();
            call(&mut e, 28, &[ids.class, ids.init, input])
        });
        let input = e.new_string(child).unwrap();
        let result = call(&mut e, 28, &[ids.class, ctor, dir, input]);
        let id = jni::resolve_reference(&e, result).unwrap();
        let prefix = &e.java_instances.values[&id].fields
            [&("java/io/File".into(), "prefixLength".into(), "I".into())];
        assert_eq!(*prefix, Value::Int(i32::from(expected.starts_with('/'))));
        let path = call(&mut e, 34, &[result, ids.path]);
        assert_eq!(string(&mut e, path), expected);
        if dir != 0 && matches!(child, "" | "/") {
            let base = call(&mut e, 34, &[dir, ids.path]);
            assert_eq!(call(&mut e, 24, &[base, path]), 1);
        }
    }
    assert_eq!(call(&mut e, 28, &[ids.class, ctor, 0, 0]), 0);
    check_null_path(&mut e);
}

#[test]
fn system_get_property_uses_guest_values_and_returns_the_original_default_only_if_missing() {
    let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
    jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    let mirror = e.intern_class("java/lang/System").unwrap();
    let class = call(&mut e, 21, &[mirror]);
    let [get, get_or] = [
        "(Ljava/lang/String;)Ljava/lang/String;",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    ]
    .map(|signature| {
        let [name, sig] = ["getProperty", signature].map(|text| {
            let addr = e.alloc_data(text.len() as u64 + 1, 8).unwrap();
            e.write(addr, format!("{text}\0").as_bytes()).unwrap();
            addr
        });
        let id = call(&mut e, 113, &[class, name, sig]);
        assert_eq!(jni::pending(&e), None);
        assert_ne!(id, 0);
        id
    });
    assert_ne!(get, get_or);
    let default = e.new_string("fallback").unwrap();
    let fallback = call(&mut e, 21, &[default]);

    // Cover built-in defaults, the changeable table and a present but empty value.
    for (key, expected) in [
        ("file.encoding", "UTF-8"),
        ("user.name", "guest"),
        ("user.home", ""),
    ] {
        let raw = e.new_string(key).unwrap();
        let key = call(&mut e, 25, &[raw]);
        let value = call(&mut e, 114, &[class, get, key]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(string(&mut e, value), expected);
        let with_default = call(&mut e, 114, &[class, get_or, key, fallback]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(call(&mut e, 24, &[value, with_default]), 1);
    }

    let raw = e.new_string("test.missing.property").unwrap();
    let missing = call(&mut e, 25, &[raw]);
    assert_eq!(call(&mut e, 114, &[class, get, missing]), 0);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(call(&mut e, 114, &[class, get_or, missing, 0]), 0);
    assert_eq!(jni::pending(&e), None);
    let result = call(&mut e, 114, &[class, get_or, missing, fallback]);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(string(&mut e, result), "fallback");
    assert_eq!(call(&mut e, 24, &[result, fallback]), 1);
    assert_eq!(call(&mut e, 114, &[class, get, missing]), 0);
    assert_eq!(jni::pending(&e), None);

    let raw = e.new_string("").unwrap();
    let empty = call(&mut e, 25, &[raw]);
    for (key, expected) in [
        (0, "java/lang/NullPointerException"),
        (empty, "java/lang/IllegalArgumentException"),
    ] {
        for args in [&[class, get, key][..], &[class, get_or, key, fallback][..]] {
            assert_eq!(call(&mut e, 114, args), 0);
            assert_eq!(e.pending_exception_class(), Some(expected));
            call(&mut e, 17, &[]);
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn canonical_file_uses_only_guest_mounts_and_returns_a_distinct_file() {
    let (mut e, ids) = fixture();
    e.mount_writable(b"/guest/cache").unwrap();
    e.mount_read_only(b"/guest/readonly", []).unwrap();
    let canonical = method(
        &mut e,
        ids.class,
        "getCanonicalPath",
        "()Ljava/lang/String;",
    );
    let canonical_file = method(&mut e, ids.class, "getCanonicalFile", "()Ljava/io/File;");
    for (input, expected) in [
        ("cache/", "/guest/cache"),
        ("cache/./missing/../缓存", "/guest/cache/缓存"),
        ("/guest/readonly/a/../name", "/guest/readonly/name"),
    ] {
        let raw = e.new_string(input).unwrap();
        let file = call(&mut e, 28, &[ids.class, ids.init, raw]);
        let value = call(&mut e, 34, &[file, canonical]);
        assert_eq!(string(&mut e, value), expected);
        let copy = call(&mut e, 34, &[file, canonical_file]);
        assert_eq!(call(&mut e, 24, &[file, copy]), 0);
        let path = call(&mut e, 34, &[copy, ids.path]);
        assert_eq!(string(&mut e, path), expected);
    }
    let raw = e.new_string("cache/\0").unwrap();
    let file = call(&mut e, 28, &[ids.class, ids.init, raw]);
    assert_eq!(call(&mut e, 34, &[file, canonical]), 0);
    let object = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/io/IOException"
    );
}
