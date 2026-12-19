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
