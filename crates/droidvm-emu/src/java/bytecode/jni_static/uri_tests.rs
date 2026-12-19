use super::super::file_jni_tests::{call, method};
use crate::{jni, strings, Engine};

#[test]
fn parse_and_virtual_uri_accessors_resolve_via_all_three_jni_abis() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class("android/net/Uri").unwrap();
    let [name, desc] = ["parse\0", "(Ljava/lang/String;)Landroid/net/Uri;\0"].map(|value| {
        let ptr = e.alloc_data(value.len() as u64, 8).unwrap();
        e.write(ptr, value.as_bytes()).unwrap();
        ptr
    });
    let parse = call(&mut e, 113, &[class, name, desc]);
    assert_ne!(parse, 0);
    let host = method(&mut e, class, "getHost", "()Ljava/lang/String;");
    let render = method(&mut e, class, "toString", "()Ljava/lang/String;");
    let raw = e.new_string("content://a%20b:42/x").unwrap();
    let args = e.alloc_data(8, 8).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    e.write_u64(args, raw).unwrap();
    for (i, value) in [raw, list, args].into_iter().enumerate() {
        let uri = call(&mut e, 114 + i as u32, &[class, parse, value]);
        assert_ne!(uri, 0);
        let returned = call(&mut e, 34, &[uri, render]);
        assert_eq!(jni::resolve_reference(&e, returned).unwrap(), raw);
        let result = call(&mut e, 34 + i as u32, &[uri, host, [0, list, args][i]]);
        let object = jni::resolve_reference(&e, result).unwrap();
        assert_eq!(
            strings::contents(&e, object).unwrap().as_ref(),
            [97, 32, 98]
        );
        assert_eq!(jni::pending(&e), None);
    }
    assert_eq!(call(&mut e, 114, &[class, parse, 0]), 0);
    assert!(jni::pending(&e).is_some());
}
