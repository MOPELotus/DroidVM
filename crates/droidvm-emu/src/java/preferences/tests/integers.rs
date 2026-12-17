use super::*;
use Register::{Reference, Word};

const PATH: &str = "/data/user/0/example.app/shared_prefs/ints.xml";

fn setup(xml: &[u8]) -> (Engine, u64) {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    e.seed_writable_file(PATH, xml).unwrap();
    let store = prefs(&mut e, ctx, pkg, "ints").unwrap();
    (e, store)
}
fn int(e: &mut Engine, store: u64, key: u64, default: i32) -> i32 {
    let Returned::Word(v) =
        invoke(e, store, "getInt", &[Reference(key), Word(default as u32)]).unwrap()
    else {
        panic!()
    };
    v as i32
}
#[test]
fn staged_int_changes_publish_signed_values_and_survive_xml_reload() {
    let (mut e, store) = setup(
        br#"<map>
        <string name="k">old</string>
        <int value="-2147483648"/>
        <int name="k" value="+021"/>
    </map>"#,
    );
    let k = e.new_string("k").unwrap();
    let missing = e.new_string("missing").unwrap();
    assert_eq!(int(&mut e, store, missing, -17), -17);
    assert_eq!(int(&mut e, store, 0, 7), i32::MIN);
    let Returned::Reference(editor) = invoke(&mut e, store, "edit", &[]).unwrap() else {
        panic!()
    };
    let put = |e: &mut Engine, key, value: i32| {
        assert_eq!(
            invoke(e, editor, "putInt", &[key, Word(value as u32)]).unwrap(),
            Returned::Reference(editor)
        );
    };
    put(&mut e, Reference(k), 0);
    put(&mut e, Reference(k), i32::MAX);
    put(&mut e, Word(0), -12);
    assert_eq!(int(&mut e, store, k, 0), 21);
    assert_eq!(
        invoke(&mut e, editor, "apply", &[]).unwrap(),
        Returned::Void
    );
    assert_eq!(int(&mut e, store, k, 0), i32::MAX);
    assert_eq!(int(&mut e, store, 0, 42), -12);
    e.drain_guest_preference_writes().unwrap();
    let bytes = e.writable_file_bytes(PATH).unwrap();
    let xml = std::str::from_utf8(&bytes).unwrap();
    assert!(xml.contains(r#"<int value="-12" />"#));
    assert!(xml.contains(r#"<int name="k" value="2147483647" />"#));
    assert!(matches!(
        load(&mut e, PATH).unwrap()[&None],
        Preference::Int(-12)
    ));
    let generation = loaded(&e, store).unwrap().memory;
    put(&mut e, Reference(k), i32::MAX);
    assert_eq!(
        invoke(&mut e, editor, "commit", &[]).unwrap(),
        Returned::Word(1)
    );
    assert_eq!(loaded(&e, store).unwrap().memory, generation);
    put(&mut e, Reference(k), i32::MIN);
    invoke(&mut e, editor, "commit", &[]).unwrap();
    assert!(matches!(
        load(&mut e, PATH).unwrap()[&Some(vec![107])],
        Preference::Int(i32::MIN)
    ));
}
#[test]
fn getters_throw_both_directions_instead_of_coercing_values() {
    let (mut e, store) = setup(
        br#"<map>
        <int name="i" value="1"/>
        <string name="s">1</string>
        <boolean name="b" value="true"/>
        <set name="t"/>
    </map>"#,
    );
    for (getter, key, source, target) in [
        ("getInt", "s", "java.lang.String", "java.lang.Integer"),
        ("getInt", "b", "java.lang.Boolean", "java.lang.Integer"),
        ("getInt", "t", "java.util.HashSet", "java.lang.Integer"),
        ("getString", "i", "java.lang.Integer", "java.lang.String"),
        ("getBoolean", "i", "java.lang.Integer", "java.lang.Boolean"),
        ("getStringSet", "i", "java.lang.Integer", "java.util.Set"),
    ] {
        let name = e.new_string(key).unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            invoke(&mut e, store, getter, &[Reference(name), Word(0)])
        else {
            panic!()
        };
        let message = throwable::to_string(&mut e, object).unwrap();
        assert_eq!(
            text(&e, message).unwrap(),
            format!("java.lang.ClassCastException: {source} cannot be cast to {target}")
        );
    }
}
#[test]
fn xml_int_uses_java_decimal_digits_and_typed_method_declarations() {
    let values = parse("<map><int value='-５٢'/></map>".as_bytes()).unwrap();
    assert!(matches!(values[&None], Preference::Int(-52)));
    for (owner, name, descriptor) in [
        (INTERFACE, "getInt", "(Ljava/lang/String;I)I"),
        (
            editor::INTERFACE,
            "putInt",
            "(Ljava/lang/String;I)Landroid/content/SharedPreferences$Editor;",
        ),
    ] {
        let target = MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        assert_eq!(interface(&target), Some(owner));
        assert_eq!(
            interface(&MemberReference {
                descriptor: "(Ljava/lang/String;Z)Z".into(),
                ..target
            }),
            None
        );
    }
}

#[test]
fn invalid_int_xml_never_supplies_a_default() {
    for tag in [
        "<int/>",
        "<int value='-2147483649'/>",
        "<int value='2147483648'/>",
        "<int value=' 1'/>",
        "<int value='0x1'/>",
        "<int value='3'> </int>",
    ] {
        assert!(
            parse(format!("<map>{tag}</map>").as_bytes()).is_err(),
            "{tag}"
        );
    }
}
