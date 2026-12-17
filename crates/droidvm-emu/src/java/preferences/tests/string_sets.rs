use super::*;
use crate::java::{bootstrap, bytecode::hash_set, classes};
use Register::{Reference, Word};

fn setup() -> (Engine, u64, u64) {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let store = prefs(&mut e, ctx, pkg, "sets").unwrap();
    let Returned::Reference(id) = invoke(&mut e, store, "edit", &[]).unwrap() else {
        panic!()
    };
    (e, store, id)
}

fn get_set(e: &mut Engine, store: u64, default: u64) -> u64 {
    let Returned::Reference(id) =
        invoke(e, store, "getStringSet", &[Word(0), Reference(default)]).unwrap()
    else {
        panic!()
    };
    id
}

fn add(e: &mut Engine, id: u64, value: u64) {
    let target = MemberReference {
        owner: "Ljava/util/Set;".into(),
        name: "add".into(),
        descriptor: "(Ljava/lang/Object;)Z".into(),
    };
    assert_eq!(
        hash_set::invoke_call(e, IMPL, &target, id, &[Reference(value)], true).unwrap(),
        Some(Returned::Word(1))
    );
}

#[test]
fn linked_and_plain_sets_are_copied_before_publication_and_compared_by_contents() {
    let (mut e, store, editor) = setup();
    let source = bootstrap::new_default(&mut e, IMPL, "Ljava/util/LinkedHashSet;").unwrap();
    let first = e.new_string("🥕<&>").unwrap();
    let second = e.new_string("").unwrap();
    add(&mut e, source, first);
    add(&mut e, source, second);
    assert_eq!(
        invoke(
            &mut e,
            editor,
            "putStringSet",
            &[Word(0), Reference(source)]
        )
        .unwrap(),
        Returned::Reference(editor)
    );
    let late = e.new_string("late").unwrap();
    add(&mut e, source, late);
    assert_eq!(get_set(&mut e, store, source), source);
    invoke(&mut e, editor, "apply", &[]).unwrap();
    let stored = get_set(&mut e, store, 0);
    assert_ne!(stored, source);
    assert_eq!(e.java_instances.values[&stored].class, hash_set::SET);
    assert_eq!(sets::elements(&e, stored).unwrap(), [first, second]);
    let copy = e.new_string("🥕<&>").unwrap();
    let reverse = sets::copy_strings(&mut e, vec![second, copy]).unwrap();
    invoke(
        &mut e,
        editor,
        "putStringSet",
        &[Word(0), Reference(reverse)],
    )
    .unwrap();
    add(&mut e, reverse, late);
    assert_eq!(
        invoke(&mut e, editor, "commit", &[]).unwrap(),
        Returned::Word(1)
    );
    assert_eq!(get_set(&mut e, store, 0), stored);
    assert_eq!(loaded(&e, store).unwrap().memory, 1);
    let Preference::StringSet(reloaded) = load(&mut e, &format!("{DIR}/sets.xml")).unwrap()[&None]
    else {
        panic!()
    };
    let names = sets::elements(&e, reloaded)
        .unwrap()
        .into_iter()
        .map(|id| text(&e, id).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["🥕<&>", ""]);
}

#[test]
fn empty_set_is_not_a_null_set_and_defaults_preserve_identity() {
    let (mut e, store, editor) = setup();
    let tid = e.current_tid;
    let class = "java/util/Collections";
    classes::initialize_engine(&mut e, class, tid).unwrap();
    let Value::Reference(empty) =
        e.java_methods.classes[class].fields[&("EMPTY_SET".into(), "Ljava/util/Set;".into())]
    else {
        panic!()
    };
    assert_eq!(get_set(&mut e, store, empty), empty);
    invoke(&mut e, editor, "putStringSet", &[Word(0), Reference(empty)]).unwrap();
    invoke(&mut e, editor, "commit", &[]).unwrap();
    let stored = get_set(&mut e, store, 0);
    assert_ne!(stored, empty);
    assert_eq!(sets::elements(&e, stored).unwrap(), [] as [u64; 0]);
    let file = load(&mut e, &format!("{DIR}/sets.xml")).unwrap();
    assert!(matches!(file[&None], Preference::StringSet(_)));
    invoke(&mut e, editor, "putStringSet", &[Word(0), Word(0)]).unwrap();
    invoke(&mut e, editor, "commit", &[]).unwrap();
    assert_eq!(get_set(&mut e, store, empty), empty);
}

#[test]
fn typed_sets_deduplicate_xml_and_propagate_cast_failures() {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let xml=br#"<map><set><string>one</string><string>one</string></set><boolean name="val" value="true"/></map>"#;
    e.seed_writable_file(&format!("{DIR}/sets.xml"), xml)
        .unwrap();
    let store = prefs(&mut e, ctx, pkg, "sets").unwrap();
    let set = get_set(&mut e, store, 0);
    assert_eq!(sets::elements(&e, set).unwrap().len(), 1);
    let name = e.new_string("val").unwrap();
    for (method, key) in [
        ("getBoolean", Word(0)),
        ("getString", Word(0)),
        ("getStringSet", Reference(name)),
    ] {
        let Err(Error::UncaughtJavaException { object }) =
            invoke(&mut e, store, method, &[key, Word(0)])
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/ClassCastException"
        );
    }
    let Returned::Reference(editor) = invoke(&mut e, store, "edit", &[]).unwrap() else {
        panic!()
    };
    add(&mut e, set, store);
    assert!(invoke(&mut e, editor, "putStringSet", &[Word(0), Reference(set)]).is_err());
    assert!(parse(b"<map><set><boolean value='false'/></set></map>").is_err());
    assert!(parse(b"<map><set><string><set/></string></set></map>").is_err());
}
