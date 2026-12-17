use super::*;
use crate::java::{application, constructors::assign, instances, values::Value};
use std::sync::Arc;

const DIR: &str = "/data/user/0/example.app/shared_prefs";

fn fixture() -> (Engine, u64, u64) {
    let (mut e, _, pkg, _, _, context) = application::context_fixture();
    let data = e.new_string("/data/user/0/example.app").unwrap();
    let dir = instances::allocate(&mut e, PACKAGE, "Ljava/io/File;").unwrap();
    file::initialize(&mut e, dir, data).unwrap();
    assign(
        &mut e,
        pkg,
        PACKAGE,
        "mCredentialProtectedDataDirFile",
        "Ljava/io/File;",
        Value::Reference(dir),
    )
    .unwrap();
    assign(&mut e, context, CONTEXT, "mFlags", "I", Value::Int(0x10)).unwrap();
    (e, context, pkg)
}

fn prefs(e: &mut Engine, context: u64, pkg: u64, name: &str) -> Result<u64, Error> {
    let name = e.new_string(name)?;
    open(
        e,
        context,
        pkg,
        &[Register::Reference(name), Register::Word(0)],
    )
}

fn get(e: &Engine, id: u64, key: u64, default: u64) -> u64 {
    get_string(e, id, &[key, default].map(Register::Reference)).unwrap()
}

#[test]
fn only_declared_absence_can_supply_the_default() {
    let (mut e, ctx, pkg) = fixture();
    assert!(
        matches!(prefs(&mut e, ctx, pkg, "user"), Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("unlock state"))
    );
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    assert!(
        matches!(prefs(&mut e, ctx, pkg, "user"), Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("unmodeled guest path"))
    );
    e.declare_absent_paths([format!("{DIR}/user.xml.bak").into_bytes()])
        .unwrap();
    assert!(prefs(&mut e, ctx, pkg, "user").is_err());
    assert!(e.java_methods.preferences.cache.is_empty());
    e.declare_absent_paths([format!("{DIR}/user.xml").into_bytes()])
        .unwrap();
    let id = prefs(&mut e, ctx, pkg, "user").unwrap();
    let default = e.new_string("default").unwrap();
    assert_eq!(get(&e, id, 0, default), default);
    assert_eq!(get(&e, id, default, 0), 0);
}

#[test]
fn strings_use_utf16_keys_and_the_same_package_file_snapshot() {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    let xml = r#"<?xml version="1.0" encoding="utf-8"?>
    <map>
      <string name="☀">old</string>
      <string name="☀">A &amp; B<![CDATA[<z>]]></string>
      <string name=""/>
      <string>unnamed</string>
    </map>"#;
    e.mount_read_only(
        DIR.as_bytes(),
        [(b"user.xml".to_vec(), Arc::from(xml.as_bytes()))],
    )
    .unwrap();
    let id = prefs(&mut e, ctx, pkg, "user").unwrap();
    assert_eq!(id, prefs(&mut e, ctx, pkg, "user").unwrap());
    let other = prefs(&mut e, ctx, pkg, "other").unwrap();
    assert_ne!(id, other);
    let sun = e.new_string("☀").unwrap();
    let value = get(&e, id, sun, 0);
    assert_eq!(text(&e, value).unwrap(), "A & B<z>");
    assert_eq!(get(&e, other, sun, 0), 0);
    let same = e.new_string("☀").unwrap();
    assert_eq!(get(&e, id, same, sun), value);
    assert_eq!(text(&e, get(&e, id, 0, 0)).unwrap(), "unnamed");
    let empty = e.new_string("").unwrap();
    assert_eq!(text(&e, get(&e, id, empty, sun)).unwrap(), "");
}

#[test]
fn invalid_inputs_and_locked_storage_do_not_publish_objects() {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(false).unwrap();
    assert!(e.configure_guest_user_unlocking_or_unlocked(true).is_err());
    for (name, expected) in [
        ("../user", "java/lang/IllegalArgumentException"),
        ("user", "java/lang/IllegalStateException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = prefs(&mut e, ctx, pkg, name) else {
            panic!("expected guest exception")
        };
        assert_eq!(e.java_instances.values[&object].class, expected);
    }
    assert!(open(&mut e, ctx, pkg, &[Register::Word(0), Register::Word(4)]).is_err());
    assert!(e.java_methods.preferences.entries.is_empty());
}

#[test]
fn backup_recovery_and_unimplemented_xml_are_not_silent_cache_misses() {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    e.seed_writable_file(&format!("{DIR}/user.xml.bak"), b"<map/>")
        .unwrap();
    e.seed_writable_file(&format!("{DIR}/user.xml"), b"<map/>")
        .unwrap();
    assert!(
        matches!(prefs(&mut e, ctx, pkg, "user"), Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("backup"))
    );
    for (i, xml) in [
        "<map>",
        "<map><int name='n' value='1'/></map>",
        "<map><string><string/></string></map>",
        "<!DOCTYPE map [<!ENTITY test 'x'>]><map/>",
    ]
    .iter()
    .enumerate()
    {
        e.seed_writable_file(&format!("{DIR}/file{i}.xml"), xml.as_bytes())
            .unwrap();
        assert!(prefs(&mut e, ctx, pkg, &format!("file{i}")).is_err());
    }
    assert!(e.java_methods.preferences.entries.is_empty());
}
