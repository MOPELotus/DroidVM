use super::*;
use crate::java::bytecode::{Register, Returned};
use droidvm_apk::{dex::MemberReference, ProviderEntry, ProviderValue};

fn provider() -> ProviderEntry {
    let entries = [
        ("BB", ProviderValue::Text("one".into())),
        ("Aa", ProviderValue::Text("two".into())),
        ("first!", ProviderValue::Integer(42)),
        ("Z", ProviderValue::Boolean(true)),
    ];
    ProviderEntry {
        name: ".Provider".into(),
        authorities: "example".into(),
        presentation: droidvm_apk::ProviderPresentation::default(),
        enabled: true,
        exported: false,
        direct_boot_aware: false,
        read_permission: None,
        write_permission: None,
        grant_uri_permissions: false,
        force_uri_permissions: false,
        syncable: false,
        visible_to_instant_apps: false,
        multiprocess: false,
        process: None,
        init_order: 0,
        meta_data_order: entries.iter().map(|(k, _)| (*k).into()).collect(),
        meta_data: entries.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    }
}

fn call(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let desc = match name {
        "getString" if args.len() == 2 => {
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
        }
        "getString" => "(Ljava/lang/String;)Ljava/lang/String;",
        "getInt" if args.len() == 2 => "(Ljava/lang/String;I)I",
        "getInt" => "(Ljava/lang/String;)I",
        "keySet" => "()Ljava/util/Set;",
        "iterator" => "()Ljava/util/Iterator;",
        "hasNext" => "()Z",
        "next" => "()Ljava/lang/Object;",
        _ => panic!(),
    };
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: desc.into(),
    };
    let opcode = if matches!(owner, OWNER | BASE) {
        0x6e
    } else {
        0x72
    };
    Ok(invoke(e, "example/Test", &target, id, args, opcode)?.unwrap())
}
fn object(value: Returned) -> u64 {
    let Returned::Reference(id) = value else {
        panic!()
    };
    id
}

#[test]
fn keys_are_cached_and_iterators_have_independent_positions_in_signed_hash_order() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = e.new_metadata_bundle(Some(&provider())).unwrap();
    let set = object(call(&mut e, id, BASE, "keySet", &[]).unwrap());
    assert_eq!(set, object(call(&mut e, id, OWNER, "keySet", &[]).unwrap()));
    let mut iterator = || object(call(&mut e, set, "java/util/Set", "iterator", &[]).unwrap());
    let (a, b) = (iterator(), iterator());
    assert_ne!(a, b);
    let iter = "java/util/Iterator";
    for name in ["first!", "Z", "BB", "Aa"] {
        assert_eq!(
            call(&mut e, a, iter, "hasNext", &[]).unwrap(),
            Returned::Word(1)
        );
        let key = object(call(&mut e, a, iter, "next", &[]).unwrap());
        assert_eq!(
            key,
            e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
        if name == "first!" {
            assert_eq!(object(call(&mut e, b, iter, "next", &[]).unwrap()), key);
        }
    }
    assert_eq!(
        call(&mut e, a, iter, "hasNext", &[]).unwrap(),
        Returned::Word(0)
    );
    assert_eq!(
        call(&mut e, b, iter, "hasNext", &[]).unwrap(),
        Returned::Word(1)
    );
    let Err(Error::UncaughtJavaException { object }) = call(&mut e, a, iter, "next", &[]) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/util/NoSuchElementException"
    );
}

#[test]
fn lookup_returns_the_same_value_or_the_callers_default() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = e.new_metadata_bundle(Some(&provider())).unwrap();
    let d = e.new_string("unchanged").unwrap();
    for (key, value) in [
        ("BB", Some("one")),
        ("Aa", Some("two")),
        ("missing", None),
        ("Z", None),
        ("first!", None),
    ] {
        let k = Register::Reference(e.new_string(key).unwrap());
        let first = object(call(&mut e, id, BASE, "getString", &[k]).unwrap());
        let default =
            object(call(&mut e, id, OWNER, "getString", &[k, Register::Reference(d)]).unwrap());
        if let Some(v) = value {
            assert_eq!(first, default);
            assert_eq!(
                &*crate::strings::contents(&e, first).unwrap(),
                v.encode_utf16().collect::<Vec<_>>()
            );
        } else {
            assert_eq!((first, default), (0, d));
        }
    }
    assert_eq!(
        call(&mut e, id, BASE, "getString", &[Register::Word(0)]).unwrap(),
        Returned::Reference(0)
    );
}

#[test]
fn empty_metadata_is_absent_and_unsupported_data_fails() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let mut p = provider();
    p.meta_data.insert("BB".into(), ProviderValue::FloatBits(0));
    assert!(e.new_metadata_bundle(Some(&p)).is_err());
    p.meta_data.clear();
    assert!(e.new_metadata_bundle(Some(&p)).is_err());
    p.meta_data_order.clear();
    assert_eq!(e.new_metadata_bundle(Some(&p)).unwrap(), 0);
    let empty = e.new_empty_bundle().unwrap();
    let keys = object(call(&mut e, empty, BASE, "keySet", &[]).unwrap());
    let it = object(call(&mut e, keys, "java/util/Set", "iterator", &[]).unwrap());
    assert_eq!(
        call(&mut e, it, "java/util/Iterator", "hasNext", &[]).unwrap(),
        Returned::Word(0)
    );
}

#[test]
fn integer_reads_keep_resource_ids_and_warn_only_on_type_mismatch() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let mut entry = provider();
    entry
        .meta_data
        .insert("Aa".into(), ProviderValue::Resource(0x7f0f_0001));
    let id = e.new_metadata_bundle(Some(&entry)).unwrap();
    for (name, expected) in [
        ("Aa", Some(0x7f0f_0001)),
        ("first!", Some(42)),
        ("missing", None),
    ] {
        let key = Register::Reference(e.new_string(name).unwrap());
        assert_eq!(
            call(&mut e, id, BASE, "getInt", &[key]).unwrap(),
            Returned::Word(expected.unwrap_or(0))
        );
        assert_eq!(
            call(
                &mut e,
                id,
                OWNER,
                "getInt",
                &[key, Register::Word(u32::MAX)]
            )
            .unwrap(),
            Returned::Word(expected.unwrap_or(u32::MAX))
        );
    }
    assert_eq!(get_int(&mut e, id, 0, -17).unwrap(), -17);
    assert!(e.main_log.records().is_empty());
    for (key, class) in [("BB", "String"), ("Z", "Boolean")] {
        let k = e.new_string(key).unwrap();
        let start = e.main_log.records().len();
        assert_eq!(get_int(&mut e, id, k, -17).unwrap(), -17);
        assert_eq!(&e.main_log.records()[start], format!("\x05Bundle\0Key {key} expected Integer but value was a java.lang.{class}.  The default value -17 was returned.\0").as_bytes());
        assert!(e.main_log.records()[start + 1]
            .starts_with(b"\x05Bundle\0Attempt to cast generated internal exception:"));
    }
}
