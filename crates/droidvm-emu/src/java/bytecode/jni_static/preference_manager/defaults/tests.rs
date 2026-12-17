use super::super::{definitions, invoke, tests::context, OWNER};
use super::*;
use droidvm_apk::resources::{XmlAttribute, XmlElement};
const DIR: &str = "/data/user/0/example.app/shared_prefs";

fn attr(name: &str, id: u32, kind: u8, data: u32, literal: Option<&str>) -> XmlAttribute {
    XmlAttribute {
        namespace: Some("http://schemas.android.com/apk/res/android".into()),
        name: name.into(),
        id: Some(id),
        kind,
        data,
        text: literal.map(str::to_owned),
    }
}

fn node(depth: usize, tag: &str, attributes: Vec<XmlAttribute>) -> XmlElement {
    XmlElement {
        depth,
        name: tag.into(),
        attributes,
    }
}

fn item(tag: &str, key: &str, kind: u8, data: u32) -> XmlElement {
    node(
        1,
        tag,
        vec![
            attr("key", 0x0101_01e8, 3, 0, Some(key)),
            attr("defaultValue", 0x0101_01ed, kind, data, None),
        ],
    )
}

#[test]
fn framework_types_choose_coercion_and_nonpersistent_values_are_ignored() {
    let mut disabled = item("CheckBoxPreference", "private", 0x12, 1);
    disabled
        .attributes
        .push(attr("persistent", 0x0101_000d, 0x12, 0, None));
    let nodes = [
        node(0, "PreferenceScreen", vec![]),
        item("ListPreference", "ref", 1, 0x7f09_0017),
        item("EditTextPreference", "count", 0x10, (-42i32) as u32),
        item("CheckBoxPreference", "enabled", 0x12, u32::MAX),
        disabled,
    ];
    let values = xml::read(&nodes, |id| {
        assert_eq!(id, 0x7f09_0017);
        Ok("selected".into())
    })
    .unwrap();
    assert_eq!(
        values,
        [
            ("ref".into(), Value::Text("selected".into())),
            ("count".into(), Value::Text("-42".into())),
            ("enabled".into(), Value::Boolean(true)),
        ]
    );
}

#[test]
fn invalid_documents_are_not_silently_treated_as_empty() {
    let mut wrong = item("ListPreference", "x", 0x10, 7);
    wrong.attributes[0].id = Some(0x0101_01ed);
    let mut bad_depth = item("CheckBoxPreference", "y", 0x12, 1);
    bad_depth.depth = 2;
    for bad in [
        wrong,
        bad_depth,
        item("custom.Widget", "z", 3, 0),
        item("EditTextPreference", "attr", 2, 7),
    ] {
        let nodes = [node(0, "PreferenceScreen", vec![]), bad];
        assert!(xml::read(&nodes, |_| panic!()).is_err());
    }
}

#[test]
fn initialized_marker_skips_resource_access_unless_reread_is_requested() {
    let (mut e, app, _) = context();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let file = format!("{DIR}/{MARKER}.xml");
    e.seed_writable_file(
        &file,
        format!("<map><boolean name='{MARKER}' value='true'/></map>").as_bytes(),
    )
    .unwrap();
    let name = e.new_string("custom").unwrap();
    for (index, mut args) in [
        (2, vec![Reference(app), Word(0), Word(0)]),
        (
            3,
            vec![Reference(app), Reference(name), Word(0), Word(0), Word(0)],
        ),
    ] {
        let method = definitions(OWNER).nth(index).unwrap();
        assert_eq!(
            invoke(&mut e, OWNER, &method, &args).unwrap(),
            Some(Returned::Void)
        );
        *args.last_mut().unwrap() = Word(1);
        assert!(invoke(&mut e, OWNER, &method, &args).is_err());
    }
    assert!(e
        .writable_file_bytes(&format!("{DIR}/custom.xml"))
        .is_none());
}

#[test]
fn defaults_are_batched_and_existing_choices_and_type_errors_are_preserved() {
    let (mut e, app, _) = context();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let file = format!("{DIR}/custom.xml");
    let original = br#"<map><string name="selected">mine</string></map>"#;
    e.seed_writable_file(&file, original).unwrap();
    let name = e.new_string("custom").unwrap();
    let target = open(&mut e, app, name, 0).unwrap();
    let bad = vec![
        ("added".into(), Value::Boolean(true)),
        ("selected".into(), Value::Boolean(true)),
    ];
    assert!(matches!(
        initialize(&mut e, target, bad),
        Err(Error::UncaughtJavaException { .. })
    ));
    let added = e.new_string("added").unwrap();
    assert!(!preferences::contains(&e, target, added).unwrap());
    let good = vec![
        ("added".into(), Value::Boolean(false)),
        ("selected".into(), Value::Text("default".into())),
    ];
    initialize(&mut e, target, good).unwrap();
    assert!(preferences::contains(&e, target, added).unwrap());
    assert_eq!(e.writable_file_bytes(&file).unwrap(), original);
    e.drain_guest_preference_writes().unwrap();
    let text = String::from_utf8(e.writable_file_bytes(&file).unwrap()).unwrap();
    assert!(text.contains(">mine</string>") && text.contains("value=\"false\""));
}
