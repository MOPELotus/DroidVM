use super::*;
use crate::java::bootstrap::{
    new_default,
    uri::{authority as get_authority, components},
};

pub(super) fn builder(e: &mut Engine) -> u64 {
    new_default(e, OWNER, "Landroid/net/Uri$Builder;").unwrap()
}
fn string(e: &Engine, id: u64) -> String {
    String::from_utf16(&strings::contents(e, id).unwrap()).unwrap()
}
fn set(e: &mut Engine, id: u64, name: &str, value: u64) {
    assert!(
        matches!(invoke(e,id,name,&[Register::Reference(value)]),Ok(Returned::Reference(result)) if result==id)
    );
}
fn path(e: &Engine, id: u64) -> String {
    let p = field(e, id, HIER, "path", PATH_T).unwrap();
    string(e, field(e, p, BASE, "encoded", STRING).unwrap())
}

#[test]
fn fresh_builder_creates_distinct_hierarchical_uris_with_shared_empty_parts() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let uri = build(&mut e, id).unwrap();
    let null = reference(&mut e, PART, "NULL", PART_T).unwrap();
    for name in ["authority", "query", "fragment"] {
        assert_eq!(field(&e, uri, HIER, name, PART_T).unwrap(), null);
        assert_eq!(field(&e, id, OWNER, name, PART_T).unwrap(), 0);
    }
    assert_eq!(field(&e, id, OWNER, "path", PATH_T).unwrap(), 0);
    assert_eq!(
        field(&e, uri, HIER, "path", PATH_T).unwrap(),
        reference(&mut e, PATH, "EMPTY", PATH_T).unwrap()
    );
    assert_ne!(uri, build(&mut e, id).unwrap());
    assert_eq!(get_authority(&mut e, uri).unwrap(), 0);
}

#[test]
fn builder_keeps_old_snapshots_and_encodes_each_path_segment_once() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let scheme = e.new_string("co://ntent://").unwrap();
    set(&mut e, id, "scheme", scheme);
    let authority = e.new_string("example:8080").unwrap();
    set(&mut e, id, "authority", authority);
    let first = e.new_string("a/b %🌍").unwrap();
    set(&mut e, id, "appendPath", first);
    let uri = build(&mut e, id).unwrap();
    assert_eq!(
        string(&e, field(&e, uri, HIER, "scheme", STRING).unwrap()),
        "content"
    );
    let part = field(&e, uri, HIER, "authority", PART_T).unwrap();
    let pending = sentinel(&mut e).unwrap();
    assert_eq!(field(&e, part, BASE, "encoded", STRING).unwrap(), pending);
    assert_eq!(get_authority(&mut e, uri).unwrap(), authority);
    let host = components::host(&mut e, uri).unwrap();
    assert_eq!(string(&e, host), "example:8080");
    let cached = field(&e, part, BASE, "encoded", STRING).unwrap();
    assert_eq!(string(&e, cached), "example%3A8080");
    assert_eq!(encoded(&mut e, part).unwrap(), cached);
    let empty = e.new_string("").unwrap();
    set(&mut e, id, "appendPath", empty);
    set(&mut e, id, "appendPath", 0);
    set(&mut e, id, "authority", 0);
    set(&mut e, id, "scheme", 0);
    let after = build(&mut e, id).unwrap();
    assert_eq!(path(&e, uri), "/a%2Fb%20%25%F0%9F%8C%8D");
    assert_eq!(path(&e, after), "/a%2Fb%20%25%F0%9F%8C%8D/null");
    assert_eq!(get_authority(&mut e, after).unwrap(), 0);
    assert_eq!(get_authority(&mut e, uri).unwrap(), authority);
    assert_eq!(field(&e, after, HIER, "scheme", STRING).unwrap(), 0);
}

#[test]
fn encoder_retains_safe_string_identity_and_handles_surrogate_replacement() {
    let mut e = Engine::new().unwrap();
    let safe = e.new_string("aAZ09_-!.~'()*").unwrap();
    assert_eq!(encode(&mut e, safe).unwrap(), safe);
    let units = e.new_utf16_string(&[0, 0xd800, 47, 0xdc00]).unwrap();
    let encoded = encode(&mut e, units).unwrap();
    assert_eq!(string(&e, encoded), "%00%3F%2F%3F");
}
