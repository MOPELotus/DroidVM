use super::*;
use crate::java::instances::Construction;

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) =
        e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
    else {
        panic!()
    };
    value
}

#[test]
fn empty_uri_shares_null_parts_but_distinguishes_the_uncached_path() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let empty = reference(&mut e, URI, "EMPTY", "Landroid/net/Uri;").unwrap();
    let pending = sentinel(&mut e).unwrap();
    let literal = e
        .intern_utf16_string(&"NOT CACHED".encode_utf16().collect::<Vec<_>>())
        .unwrap();
    assert_ne!(pending, literal);
    assert_eq!(
        crate::strings::contents(&e, pending).unwrap(),
        crate::strings::contents(&e, literal).unwrap()
    );
    let null = reference(&mut e, PART, "NULL", PART_T).unwrap();
    let path = reference(&mut e, PATH, "EMPTY", PATH_T).unwrap();
    assert_eq!(e.java_instances.values[&empty].class, HIER);
    assert_eq!(
        e.java_instances.values[&empty].construction,
        Construction::Complete
    );
    for name in ["authority", "query", "fragment"] {
        assert_eq!(field(&e, empty, HIER, name, PART_T), null);
    }
    assert_eq!(field(&e, empty, HIER, "path", PATH_T), path);
    assert_eq!(field(&e, empty, HIER, "uriString", STRING), pending);
    assert_eq!(field(&e, empty, ABSTRACT, "host", STRING), pending);
    assert_eq!(field(&e, null, BASE, "decoded", STRING), 0);
    assert_eq!(field(&e, path, BASE, "decoded", STRING), pending);
    assert_eq!(
        field(&e, path, BASE, "encoded", STRING),
        e.intern_utf16_string(&[]).unwrap()
    );
    let creator = reference(&mut e, URI, "CREATOR", "Landroid/os/Parcelable$Creator;").unwrap();
    assert_eq!(e.java_instances.values[&creator].class, "android/net/Uri$1");
    let hex = reference(&mut e, URI, "HEX_DIGITS", "[C").unwrap();
    for (i, u) in "0123456789ABCDEF".encode_utf16().enumerate() {
        assert_eq!(arrays::get_char(&e, hex, i as i32).unwrap(), u);
    }
    assert_eq!(
        reference(&mut e, URI, "EMPTY", "Landroid/net/Uri;").unwrap(),
        empty
    );
}

#[test]
fn parse_keeps_original_utf16_delays_decoding_and_rejects_null() {
    use crate::java::{bytecode::Register, constructors::throwable};
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, URI, tid).unwrap();
    let method = definition(URI).unwrap();
    let text = e.new_utf16_string(&[0xd800, 0x25, 0x2f, 0]).unwrap();
    let args = [Register::Reference(text)];
    let id = invoke(&mut e, URI, &method, &args).unwrap().unwrap();
    assert_ne!(invoke(&mut e, URI, &method, &args).unwrap(), Some(id));
    let owner = "android/net/Uri$StringUri";
    assert_eq!(field(&e, id, owner, "uriString", STRING), text);
    assert_eq!(
        field(&e, id, owner, "scheme", STRING),
        sentinel(&mut e).unwrap()
    );
    assert_eq!(field(&e, id, owner, "path", PATH_T), 0);
    for name in ["cachedSsi", "cachedFsi"] {
        assert_eq!(
            e.java_instances.values[&id].fields[&(owner.into(), name.into(), "I".into())],
            Value::Int(-2)
        );
    }
    for arg in [Register::Reference(0), Register::Word(0)] {
        let err = invoke(&mut e, URI, &method, &[arg]).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        let msg = throwable::message(&mut e, object).unwrap();
        assert_eq!(
            crate::strings::contents(&e, msg).unwrap().as_ref(),
            "uriString".encode_utf16().collect::<Vec<_>>()
        );
    }
}

fn parsed(e: &mut Engine, text: &str) -> u64 {
    use crate::java::bytecode::Register;
    let s = e.new_string(text).unwrap();
    invoke(e, URI, &definition(URI).unwrap(), &[Register::Reference(s)])
        .unwrap()
        .unwrap()
}

fn call(e: &mut Engine, id: u64, name: &str, descriptor: &str) -> u64 {
    use crate::java::linking::{virtual_method, Dispatch};
    let target = droidvm_apk::dex::MemberReference {
        owner: "Landroid/net/Uri;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    assert!(accessors::matches(&target));
    let (owner, index) =
        virtual_method(e, "java/lang/Object", &target, id, Dispatch::Virtual).unwrap();
    accessors::read(e, id, &owner, index).unwrap()
}

fn text(e: &Engine, id: u64) -> String {
    String::from_utf16(&crate::strings::contents(e, id).unwrap()).unwrap()
}

#[test]
fn encoded_authority_and_host_cache_independently_and_keep_plus_signs() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = parsed(&mut e, "content://u@p@%E6%B1%89+a:8080/path?x");
    let host = call(&mut e, id, "getHost", "()Ljava/lang/String;");
    assert_eq!(text(&e, host), "汉+a");
    let p = components::part(&mut e, id, false).unwrap();
    assert_eq!(
        field(&e, p, BASE, "decoded", STRING),
        sentinel(&mut e).unwrap()
    );
    let auth = call(&mut e, id, "getAuthority", "()Ljava/lang/String;");
    assert_eq!(text(&e, auth), "u@p@汉+a:8080");
    assert_eq!(auth, authority(&mut e, id).unwrap());
    assert_eq!(host, components::host(&mut e, id).unwrap());
    for (uri, expected) in [
        ("x://[::1]:9/path", "[::1]"),
        ("x://a:b?c", "a:b"),
        ("x://h\\more", "h"),
        ("x://", ""),
        ("x://a%F", "a�"),
        ("x://b%zz", "b�\0z"),
    ] {
        let id = parsed(&mut e, uri);
        let host = components::host(&mut e, id).unwrap();
        assert_eq!(text(&e, host), expected);
    }
    let id = parsed(&mut e, "opaque:host/a");
    assert_eq!(authority(&mut e, id).unwrap(), 0);
    assert_eq!(components::host(&mut e, id).unwrap(), 0);
}

fn via_list(
    e: &mut Engine,
    id: u64,
    index: Option<i32>,
) -> Result<crate::java::bytecode::Returned, Error> {
    use crate::java::bytecode::Register;
    let (name, desc) = if index.is_some() {
        ("get", "(I)Ljava/lang/Object;")
    } else {
        ("size", "()I")
    };
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/util/List;".into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    let arg = index.map(|i| Register::Word(i as u32));
    Ok(list::query(e, "java/lang/Object", &target, id, arg.as_slice(), true)?.unwrap())
}

#[test]
fn path_segments_split_before_decoding_preserve_storage_and_report_real_list_bounds() {
    use crate::java::bytecode::Returned;
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = parsed(
        &mut e,
        "content://host//a%2Fb/+/%F0%9F%98%80/z/last/?x/y#tail",
    );
    let list = call(&mut e, id, "getPathSegments", "()Ljava/util/List;");
    assert_eq!(path_segments(&mut e, id).unwrap(), list);
    assert_eq!(
        arrays::length(&e, segments::data(&e, list).unwrap()).unwrap(),
        8
    );
    assert_eq!(via_list(&mut e, list, None).unwrap(), Returned::Word(5));
    for (i, value) in ["a/b", "+", "😀", "z", "last"].into_iter().enumerate() {
        let segment = segment_at(&e, list, i as i32).unwrap();
        assert_eq!(text(&e, segment), value);
        assert_eq!(
            via_list(&mut e, list, Some(i as i32)).unwrap(),
            Returned::Reference(segment)
        );
    }
    for (i, class) in [
        (5, "java/lang/IndexOutOfBoundsException"),
        (-1, "java/lang/ArrayIndexOutOfBoundsException"),
    ] {
        let err = via_list(&mut e, list, Some(i)).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        assert_eq!(e.java_instances.values[&object].class, class);
    }
    let empty = reference(&mut e, URI, "EMPTY", "Landroid/net/Uri;").unwrap();
    let zero = path_segments(&mut e, empty).unwrap();
    assert_eq!(segment_count(&e, zero).unwrap(), 0);
    for uri in ["opaque:path", "content://host?x/y", "////", ""] {
        let parsed = parsed(&mut e, uri);
        assert_eq!(path_segments(&mut e, parsed).unwrap(), zero);
    }
}

#[test]
fn raw_and_hierarchical_strings_preserve_escapes_and_distinguish_empty_authority() {
    use crate::java::{
        bootstrap::new_default,
        bytecode::{Register, Returned},
    };
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let unfinished =
        crate::java::instances::allocate(&mut e, URI, "Landroid/net/Uri$StringUri;").unwrap();
    assert!(matches!(
        crate::java::builder::object_string(&mut e, unfinished),
        Err(Error::InvalidJavaObject(_))
    ));
    let string = "()Ljava/lang/String;";
    let raw = parsed(&mut e, "content://a%20b/a%2Fb?x#y");
    let original = field(&e, raw, components::RAW, "uriString", STRING);
    assert_eq!(call(&mut e, raw, "toString", string), original);
    assert_eq!(
        crate::java::builder::object_string(&mut e, raw).unwrap(),
        original
    );
    for (name, expected) in [
        ("getEncodedAuthority", "a%20b"),
        ("getEncodedPath", "/a%2Fb"),
        ("getPath", "/a/b"),
    ] {
        let id = call(&mut e, raw, name, string);
        assert_eq!(text(&e, id), expected);
        assert_eq!(call(&mut e, raw, name, string), id);
    }
    let opaque = parsed(&mut e, "opaque:part");
    assert_eq!(call(&mut e, opaque, "getPath", string), 0);
    let empty = reference(&mut e, URI, "EMPTY", "Landroid/net/Uri;").unwrap();
    let empty_text = call(&mut e, empty, "toString", string);
    assert_eq!(text(&e, empty_text), "");
    for (authority, expected) in [("a b", "content://a%20b/a%2Fb"), ("", "content:///a%2Fb")] {
        let b = new_default(&mut e, URI, "Landroid/net/Uri$Builder;").unwrap();
        for (name, input) in [
            ("scheme", "content"),
            ("authority", authority),
            ("appendPath", "a/b"),
        ] {
            let value = e.new_string(input).unwrap();
            builder::invoke(&mut e, b, name, &[Register::Reference(value)]).unwrap();
        }
        let Returned::Reference(uri) = builder::invoke(&mut e, b, "build", &[]).unwrap() else {
            panic!()
        };
        let id = call(&mut e, uri, "toString", string);
        assert_eq!(text(&e, id), expected);
        assert_eq!(call(&mut e, uri, "toString", string), id);
        assert_eq!(
            crate::java::builder::object_string(&mut e, uri).unwrap(),
            id
        );
    }
}
