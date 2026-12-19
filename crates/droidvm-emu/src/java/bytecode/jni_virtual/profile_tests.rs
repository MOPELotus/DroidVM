//! Resolve through public JNI slots before calling the modeled bodies.
use super::super::file_jni_tests::{call, method};
use crate::{
    java::{
        bootstrap::{self, time_unit::UNIT},
        values::Value,
    },
    jni,
    properties::Inet6Interface,
    Engine,
};

#[test]
fn time_unit_lookup_and_conversion_share_the_long_signature() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(UNIT).unwrap();
    let millis = method(&mut e, class, "toMillis", "(J)J");
    let Value::Reference(seconds) =
        e.java_methods.classes[UNIT].fields[&("SECONDS".into(), format!("L{UNIT};"))]
    else {
        panic!()
    };
    assert_eq!(
        call(&mut e, 52, &[seconds, millis, (-3_i64) as u64]),
        (-3000_i64) as u64
    );
}

#[test]
fn hash_set_lookup_reaches_mutations_and_reads_the_same_instance() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class("java/util/HashSet").unwrap();
    let set = bootstrap::new_default(&mut e, "java/lang/Object", "Ljava/util/HashSet;").unwrap();
    let add = method(&mut e, class, "add", "(Ljava/lang/Object;)Z");
    let size = method(&mut e, class, "size", "()I");
    for expected in [1, 0] {
        let value = e.new_string("item").unwrap();
        assert_eq!(call(&mut e, 37, &[set, add, value]), expected);
    }
    assert_eq!(call(&mut e, 49, &[set, size]), 1);
}

#[test]
fn network_interface_static_lookup_and_virtual_getter_share_device_input() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_ipv6_interfaces(vec![Inet6Interface {
        name: "wlan0".into(),
        index: 42,
        address: [0; 16],
        prefix_len: 64,
        scope: 0,
        flags: 0,
    }])
    .unwrap();
    let class = e.intern_class("java/net/NetworkInterface").unwrap();
    let [name, sig] = ["getNetworkInterfaces\0", "()Ljava/util/Enumeration;\0"].map(|s| {
        let ptr = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(ptr, s.as_bytes()).unwrap();
        ptr
    });
    let enumerate = call(&mut e, 113, &[class, name, sig]);
    assert_ne!(enumerate, 0);
    let values = call(&mut e, 114, &[class, enumerate]);
    let enumeration = e.intern_class("java/util/Enumeration").unwrap();
    let next = method(&mut e, enumeration, "nextElement", "()Ljava/lang/Object;");
    let item = call(&mut e, 34, &[values, next]);
    let getter = method(&mut e, class, "getIndex", "()I");
    assert_eq!(call(&mut e, 49, &[item, getter]), 42);
}

#[test]
fn mismatched_staticness_and_unmodeled_overloads_never_publish_ids() {
    use crate::java::{method_ids, Key};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    for (owner, name, desc, is_static) in [
        (UNIT, "toMillis", "(J)J", true),
        (UNIT, "toMillis", "(I)J", false),
        ("java/util/HashSet", "size", "()I", true),
        ("java/net/NetworkInterface", "getIndex", "()I", true),
        (
            "java/net/NetworkInterface",
            "getNetworkInterfaces",
            "()Ljava/util/Enumeration;",
            false,
        ),
    ] {
        let key = Key {
            class: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
            is_static,
        };
        assert!(!method_ids::discover(&mut e, &key).unwrap());
        assert!(!e.java_methods.ids.contains_key(&key));
    }
}

#[test]
fn mixed_declarations_reject_the_wrong_jni_lookup_kind() {
    use crate::java::{method_ids, Key};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    for (owner, name, desc, is_static) in [
        ("java/util/ArrayList", "size", "()I", true),
        ("java/util/List", "contains", "(Ljava/lang/Object;)Z", true),
        ("java/util/ArrayList$Itr", "hasNext", "()Z", true),
        (
            "java/util/Locale",
            "getDefault",
            "(Ljava/util/Locale$Category;)Ljava/util/Locale;",
            false,
        ),
    ] {
        let key = Key {
            class: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
            is_static,
        };
        assert!(
            !method_ids::discover(&mut e, &key).unwrap(),
            "{owner}.{name}"
        );
        assert!(!e.java_methods.ids.contains_key(&key));
    }
}

#[test]
fn array_list_methods_dispatch_on_concrete_and_interface_ids() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let list = crate::java::array_list::new(&mut e).unwrap();
    let item = e.new_string("first").unwrap();
    for (index, owner) in ["java/util/ArrayList", "java/util/List"]
        .into_iter()
        .enumerate()
    {
        let class = e.intern_class(owner).unwrap();
        let add = method(&mut e, class, "add", "(Ljava/lang/Object;)Z");
        let size = method(&mut e, class, "size", "()I");
        let get = method(&mut e, class, "get", "(I)Ljava/lang/Object;");
        assert_eq!(call(&mut e, 37, &[list, add, item]), 1);
        assert_eq!(call(&mut e, 49, &[list, size]), index as u64 + 1);
        let got = call(&mut e, 34, &[list, get, index as u64]);
        assert_eq!(jni::resolve_reference(&e, got).unwrap(), item);
    }
}
