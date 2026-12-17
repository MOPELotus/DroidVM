use super::*;
use Register::{Reference, Word};

const PATH: &str = "/data/user/0/example.app/shared_prefs/longs.xml";

fn setup() -> (Engine, u64, u64) {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let store = prefs(&mut e, ctx, pkg, "longs").unwrap();
    let Returned::Reference(editor) = invoke(&mut e, store, "edit", &[]).unwrap() else {
        panic!()
    };
    (e, store, editor)
}

fn args(key: u64, value: i64) -> [Register; 3] {
    [
        Reference(key),
        Word(value as u32),
        Word((value >> 32) as u32),
    ]
}

#[test]
fn signed_long_defaults_and_extremes_use_low_then_high_words() {
    let (mut e, store, editor) = setup();
    let key = e.new_string("k").unwrap();
    let default = -0x1234_5678_90ab_cdef_i64;
    let get = args(key, default);
    assert_eq!(
        invoke(&mut e, store, "getLong", &get).unwrap(),
        Returned::Wide(default as u64)
    );
    for value in [i64::MIN, i64::MAX, -1, 0x1234_5678_9abc_def0] {
        assert_eq!(
            invoke(&mut e, editor, "putLong", &args(key, value)).unwrap(),
            Returned::Reference(editor)
        );
        assert_eq!(
            invoke(&mut e, editor, "commit", &[]).unwrap(),
            Returned::Word(1)
        );
        assert_eq!(
            invoke(&mut e, store, "getLong", &get).unwrap(),
            Returned::Wide(value as u64)
        );
        let bytes = e.writable_file_bytes(PATH).unwrap();
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains(&format!(r#"<long name="k" value="{value}" />"#)));
        let loaded = load(&mut e, PATH).unwrap();
        assert!(matches!(loaded[&Some(vec![u16::from(b'k')])], Preference::Long(v) if v == value));
    }
    for (id, method) in [(editor, "putLong"), (store, "getLong")] {
        assert!(invoke(&mut e, id, method, &get[..2]).is_err());
        assert!(invoke(
            &mut e,
            id,
            method,
            &[Reference(key), Word(1), Reference(key)]
        )
        .is_err());
    }
}

#[test]
fn equal_numeric_values_keep_distinct_boxed_types() {
    let (mut e, store, editor) = setup();
    let wide = args(0, 0);
    for (setter, put, getter, get, from, to) in [
        (
            "putLong",
            &wide[..],
            "getInt",
            &wide[..2],
            "Long",
            "Integer",
        ),
        (
            "putInt",
            &wide[..2],
            "getLong",
            &wide[..],
            "Integer",
            "Long",
        ),
    ] {
        invoke(&mut e, editor, setter, put).unwrap();
        invoke(&mut e, editor, "apply", &[]).unwrap();
        let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, store, getter, get)
        else {
            panic!()
        };
        let description = throwable::to_string(&mut e, object).unwrap();
        assert_eq!(
            text(&e, description).unwrap(),
            format!(
                "java.lang.ClassCastException: java.lang.{from} cannot be cast to java.lang.{to}"
            )
        );
    }
}

#[test]
fn long_xml_accepts_java_digits_and_rejects_signed_overflow() {
    let parsed = parse("<map><long value='+４٢'/></map>".as_bytes()).unwrap();
    assert!(matches!(parsed[&None], Preference::Long(42)));
    for tag in [
        "<long/>",
        "<long value='9223372036854775808'/>",
        "<long value='-9223372036854775809'/>",
        "<long value=' 0'/>",
        "<long value='1L'/>",
        "<long value='42'> </long>",
    ] {
        assert!(
            parse(format!("<map>{tag}</map>").as_bytes()).is_err(),
            "{tag}"
        );
    }
    for (owner, name, descriptor) in [
        (INTERFACE, "getLong", "(Ljava/lang/String;J)J"),
        (
            editor::INTERFACE,
            "putLong",
            "(Ljava/lang/String;J)Landroid/content/SharedPreferences$Editor;",
        ),
    ] {
        let target = MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        assert_eq!(interface(&target), Some(owner));
    }
}
