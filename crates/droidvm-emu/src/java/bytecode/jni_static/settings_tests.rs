use super::super::file_jni_tests::{call, method};
use crate::java::{application::context_fixture, bootstrap::settings, classes::State};
use crate::{jni, strings, Engine, Error};

fn c_string(e: &mut Engine, text: &str) -> u64 {
    let bytes = format!("{text}\0");
    let address = e.alloc_data(bytes.len() as u64, 8).unwrap();
    e.write(address, bytes.as_bytes()).unwrap();
    address
}

#[test]
fn settings_system_reads_only_the_configured_name_through_static_jni() {
    const OUTER: &str = "android/provider/Settings";
    const OWNER: &str = "android/provider/Settings$System";
    const PARENT: &str = "android/provider/Settings$NameValueTable";
    const DESC: &str = "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;";
    let (mut e, _, _, _, _, context) = context_fixture();
    let context_class = e.intern_class("android/content/Context").unwrap();
    let resolver_method = method(
        &mut e,
        context_class,
        "getContentResolver",
        "()Landroid/content/ContentResolver;",
    );
    let resolver = call(&mut e, 34, &[context, resolver_method]);
    assert_ne!(resolver, 0);

    let class_name = c_string(&mut e, OWNER);
    let class = call(&mut e, 6, &[class_name]);
    assert_ne!(class, 0);
    assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
    let name = c_string(&mut e, "getString");
    let signature = c_string(&mut e, DESC);
    let id = call(&mut e, 113, &[class, name, signature]);
    assert_ne!(id, 0);
    assert_eq!(call(&mut e, 113, &[class, name, signature]), id);
    for owner in [OWNER, PARENT] {
        assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
    }
    assert_eq!(e.java_methods.classes[OUTER].state, State::Uninitialized);
    assert!(!settings::declared(&e, OUTER, "getString", DESC).unwrap());
    assert!(!settings::declared(
        &e,
        OWNER,
        "getStringForUser",
        "(Landroid/content/ContentResolver;Ljava/lang/String;I)Ljava/lang/String;"
    )
    .unwrap());

    let android_id_key = e.new_string("android_id").unwrap();
    assert_eq!(call(&mut e, 114, &[class, id, resolver, android_id_key]), 0);
    assert_eq!(jni::pending(&e), None);
    let expected = "fedcba9876543210";
    e.configure_android_id(expected).unwrap();
    assert!(matches!(
        e.configure_android_id("0123456789abcdef"),
        Err(Error::DeviceProfile(_))
    ));

    let args = e.alloc_data(16, 16).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, args).unwrap();
    e.write_u64(args, resolver).unwrap();
    let unknown = e.new_string("Android_ID").unwrap();
    for (key, present) in [(android_id_key, true), (unknown, false), (0, false)] {
        e.write_u64(args + 8, key).unwrap();
        for result in [
            call(&mut e, 114, &[class, id, resolver, key]),
            call(&mut e, 115, &[class, id, list]),
            call(&mut e, 116, &[class, id, args]),
        ] {
            if present {
                let object = jni::resolve_reference(&e, result).unwrap();
                assert!(strings::contents(&e, object)
                    .unwrap()
                    .iter()
                    .copied()
                    .eq(expected.encode_utf16()));
                call(&mut e, 23, &[result]);
            } else {
                assert_eq!(result, 0);
            }
        }
        assert_eq!(jni::pending(&e), None);
    }
}
