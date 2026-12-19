use super::*;
use crate::java::{constructors, instances};
use crate::{jni, RegisterARM64};
use droidvm_apk::dex::MemberReference;

fn root(e: &mut Engine, code: i32) -> u64 {
    let owner = format!("L{OWNER};");
    let id = instances::allocate(e, OWNER, &owner).unwrap();
    let ctor = MemberReference {
        owner,
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    assert!(constructors::invoke_with_int(e, &ctor, id, code).unwrap());
    id
}

fn children(e: &Engine, id: u64) -> Vec<u64> {
    array_list::contents(e, reference(e, id, "mChildren", LIST).unwrap()).unwrap()
}

fn rule(e: &mut Engine, id: u64, path: Option<&str>, code: i32) {
    let authority = e.new_string("example").unwrap();
    let path = path.map_or(0, |s| e.new_string(s).unwrap());
    add(e, id, authority, path, code).unwrap();
}

#[test]
fn preserves_insertion_order_replaces_duplicate_and_shares_prefixes() {
    let mut e = Engine::new().unwrap();
    let id = root(&mut e, 7);
    assert_eq!(field(&e, id, "mCode", "I").unwrap(), &Value::Int(7));
    assert_eq!(field(&e, id, "mWhich", "I").unwrap(), &Value::Int(-1));
    assert_eq!(reference(&e, id, "mText", STRING).unwrap(), 0);
    rule(&mut e, id, None, 0);
    rule(&mut e, id, Some("/books/#"), 1);
    rule(&mut e, id, Some("books/*/"), 2);
    rule(&mut e, id, Some("books/#//"), 3);
    let [host]: [u64; 1] = children(&e, id).try_into().unwrap();
    assert_eq!(field(&e, host, "mCode", "I").unwrap(), &Value::Int(0));
    let [books]: [u64; 1] = children(&e, host).try_into().unwrap();
    assert_eq!(field(&e, books, "mCode", "I").unwrap(), &Value::Int(-1));
    let items = children(&e, books);
    assert_eq!(items.len(), 2);
    for (i, (code, kind, name)) in [(3, 1, "#"), (2, 2, "*")].into_iter().enumerate() {
        assert_eq!(
            field(&e, items[i], "mCode", "I").unwrap(),
            &Value::Int(code)
        );
        assert_eq!(
            field(&e, items[i], "mWhich", "I").unwrap(),
            &Value::Int(kind)
        );
        let text = reference(&e, items[i], "mText", STRING).unwrap();
        assert_eq!(
            text,
            e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
    }
}

#[test]
fn empty_segments_and_utf16_are_not_normalized() {
    let mut e = Engine::new().unwrap();
    let id = root(&mut e, -1);
    rule(&mut e, id, Some("/"), 1);
    rule(&mut e, id, Some(""), 2);
    let authority = e.new_string("example").unwrap();
    let path = e.new_utf16_string(&[47, 47, 0xd800, 0]).unwrap();
    add(&mut e, id, authority, path, 3).unwrap();
    let host = children(&e, id)[0];
    let empty = children(&e, host)[0];
    let last = children(&e, empty)[0];
    assert_eq!(field(&e, host, "mCode", "I").unwrap(), &Value::Int(1));
    assert_eq!(field(&e, empty, "mCode", "I").unwrap(), &Value::Int(2));
    let text = reference(&e, last, "mText", STRING).unwrap();
    assert_eq!(strings::contents(&e, text).unwrap().as_ref(), [0xd800, 0]);
}

#[test]
fn jni_rejects_negative_code_before_null_authority_and_never_publishes_a_child() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let id = root(&mut e, -1);
    let class = e.intern_class(OWNER).unwrap();
    let data = format!("addURI\0{ADD}\0");
    let name = e.alloc_data(data.len() as u64, 8).unwrap();
    e.write(name, data.as_bytes()).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, name).unwrap();
    e.uc.reg_write(RegisterARM64::X3, name + 7).unwrap();
    jni::call(&mut e, 33).unwrap();
    let method = e.reg(0).unwrap();
    assert_ne!(method, 0);
    for (code, class) in [
        (u64::MAX, "java/lang/IllegalArgumentException"),
        (0, "java/lang/NullPointerException"),
    ] {
        e.uc.reg_write(RegisterARM64::X1, id).unwrap();
        e.uc.reg_write(RegisterARM64::X2, method).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 0).unwrap();
        e.uc.reg_write(RegisterARM64::X4, 0).unwrap();
        e.uc.reg_write(RegisterARM64::X5, code).unwrap();
        jni::call(&mut e, 61).unwrap();
        let object = jni::pending(&e).unwrap();
        assert_eq!(e.java_instances.values[&object].class, class);
        jni::call(&mut e, 17).unwrap();
        assert_eq!(children(&e, id), Vec::<u64>::new());
    }
}
