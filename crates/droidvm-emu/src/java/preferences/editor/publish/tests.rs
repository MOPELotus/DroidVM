use super::*;
use crate::java::{
    bytecode::Register::{Reference, Word},
    preferences::{
        invoke, load,
        tests::{fixture, prefs, DIR},
    },
};

const PATH: &str = "/data/user/0/example.app/shared_prefs/user.xml";

fn editor(e: &mut Engine, store: u64) -> u64 {
    let Returned::Reference(id) = invoke(e, store, "edit", &[]).unwrap() else {
        panic!("expected editor")
    };
    id
}

fn setup(xml: Option<&[u8]>) -> (Engine, u64, u64) {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    if let Some(bytes) = xml {
        e.seed_writable_file(PATH, bytes).unwrap();
    }
    let store = prefs(&mut e, ctx, pkg, "user").unwrap();
    let id = editor(&mut e, store);
    (e, store, id)
}

#[test]
fn commit_combines_editors_and_round_trips_xml_values() {
    let (mut e, store, first) = setup(Some(br#"<map><string name="old">drop</string></map>"#));
    let second = editor(&mut e, store);
    let key = e.new_string("x\t\r\n<&\"").unwrap();
    let value = e.new_string("🥕<&>\r\n\t\"").unwrap();
    invoke(
        &mut e,
        first,
        "putString",
        &[Reference(key), Reference(value)],
    )
    .unwrap();
    invoke(&mut e, first, "clear", &[]).unwrap();
    invoke(&mut e, second, "putBoolean", &[Word(0), Word(1)]).unwrap();
    for id in [first, second] {
        assert_eq!(
            invoke(&mut e, id, "commit", &[]).unwrap(),
            Returned::Word(1)
        );
    }
    let snapshot = loaded(&e, store).unwrap();
    assert_eq!((snapshot.memory, snapshot.disk), (2, 2));
    assert_eq!(snapshot.values.len(), 2);
    let from_file = load(&mut e, PATH).unwrap();
    assert!(matches!(from_file[&None], Preference::Boolean(true)));
    let name = Some(strings::contents(&e, key).unwrap().to_vec());
    assert!(same(&e, from_file[&name], Preference::String(value)).unwrap());
    assert!(e.writable_file_bytes(&format!("{PATH}.bak")).is_none());
    // Same contents object with a different identity must not replace the old reference.
    let duplicate = e.new_string("🥕<&>\r\n\t\"").unwrap();
    invoke(
        &mut e,
        second,
        "putString",
        &[Reference(key), Reference(duplicate)],
    )
    .unwrap();
    assert_eq!(commit(&mut e, second).unwrap(), Returned::Word(1));
    assert_eq!(loaded(&e, store).unwrap().memory, 2);
    assert!(matches!(loaded(&e,store).unwrap().values[&name],Preference::String(v) if v==value));
    invoke(&mut e, first, "remove", &[Reference(key)]).unwrap();
    assert_eq!(commit(&mut e, first).unwrap(), Returned::Word(1));
    assert_eq!(load(&mut e, PATH).unwrap().len(), 1);
}

#[test]
fn rejected_encoding_preserves_staging_and_preinterruption_reports_false() {
    let (mut e, store, id) = setup(None);
    let invalid = e.new_utf16_string(&[0xd800]).unwrap();
    invoke(&mut e, id, "putString", &[Word(0), Reference(invalid)]).unwrap();
    assert!(
        matches!(commit(&mut e,id),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("surrogate"))
    );
    assert!(e.writable_file_bytes(PATH).is_none());
    assert!(loaded(&e, store).unwrap().values.is_empty());
    assert_eq!(e.java_methods.preferences.editors[&id].modified.len(), 1);
    invoke(&mut e, id, "remove", &[Word(0)]).unwrap();
    let (peer, native) = crate::jni::current_peer(&e).unwrap();
    crate::jni::interrupt_status(&mut e, peer, native, true).unwrap();
    assert_eq!(commit(&mut e, id).unwrap(), Returned::Word(0));
    assert!(!crate::jni::take_interrupt(&mut e).unwrap());
    assert!(e.writable_file_bytes(PATH).is_some());
    assert!(load(&mut e, PATH).unwrap().is_empty());
}

#[test]
fn failed_rename_preserves_memory_and_the_previous_file() {
    let (mut e, store, id) = setup(Some(b"<map/>"));
    let root = e.writable_root(PATH.as_bytes()).unwrap().clone();
    let backup = format!("{PATH}.bak");
    root.create_directory(backup.as_bytes()).unwrap();
    invoke(&mut e, id, "putBoolean", &[Word(0), Word(1)]).unwrap();
    assert_eq!(commit(&mut e, id).unwrap(), Returned::Word(0));
    assert_eq!(
        invoke(&mut e, store, "getBoolean", &[Word(0), Word(0)]).unwrap(),
        Returned::Word(1)
    );
    let snapshot = loaded(&e, store).unwrap();
    assert_eq!((snapshot.memory, snapshot.disk), (1, 0));
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"<map/>");
}

#[test]
fn oversized_write_leaves_last_good_backup_and_loading_prefers_it() {
    let (mut e, _, _) = setup(Some(b"<map/>"));
    let root = e.writable_root(PATH.as_bytes()).unwrap();
    assert_eq!(
        replace(root, PATH, vec![0; droidvm_fs::MAX_WRITABLE_FILE + 1]),
        Err(27)
    );
    assert_eq!(
        root.read(format!("{PATH}.bak").as_bytes()).unwrap(),
        b"<map/>"
    );
    assert!(!root.has_file(PATH.as_bytes()));
    e.seed_writable_file(PATH, b"<invalid>").unwrap();
    assert!(load(&mut e, PATH).unwrap().is_empty());
    assert_eq!(e.writable_file_bytes(PATH).unwrap(), b"<map/>");
    assert!(e.writable_file_bytes(&format!("{PATH}.bak")).is_none());
}

#[test]
fn declared_absence_cannot_override_a_writable_result() {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    e.declare_absent_paths([PATH.as_bytes().to_vec()]).unwrap();
    let store = prefs(&mut e, ctx, pkg, "user").unwrap();
    assert!(
        matches!(invoke(&mut e,store,"edit",&[]),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("declared absence"))
    );
}
