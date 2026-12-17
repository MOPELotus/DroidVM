use super::*;
use crate::java::{
    application::context_fixture, bootstrap, constructors::assign, file, instances, values::Value,
};
use crate::{
    strings,
    syscall::{newfstatat, stat::Node},
    Engine,
};

const IMPL: &str = "android/app/ContextImpl";
const FILE: &str = "Ljava/io/File;";
pub(in crate::java::bytecode) fn fixture(flags: i32) -> (Engine, u64, u64, u64) {
    let (mut e, _, pkg, _, _, ctx) = context_fixture();
    let app = bootstrap::new_default(&mut e, IMPL, "Landroid/app/Application;").unwrap();
    e.attach_application_context(app, ctx).unwrap();
    let key = match flags {
        8 => "mDeviceProtectedDataDirFile",
        16 => "mCredentialProtectedDataDirFile",
        _ => "mDataDirFile",
    };
    let data = instances::allocate(&mut e, IMPL, FILE).unwrap();
    let path = e.new_string("/guest/app").unwrap();
    file::initialize(&mut e, data, path).unwrap();
    assign(
        &mut e,
        pkg,
        "android/app/LoadedApk",
        key,
        FILE,
        Value::Reference(data),
    )
    .unwrap();
    assign(&mut e, ctx, IMPL, "mFlags", "I", Value::Int(flags)).unwrap();
    (e, pkg, ctx, app)
}
fn path(e: &Engine, id: u64) -> String {
    String::from_utf16(&strings::contents(e, file::path(e, id).unwrap()).unwrap()).unwrap()
}
fn call(e: &mut Engine, ctx: u64, name: Option<&str>, range: bool) -> Result<u64, Error> {
    let id = match name {
        Some(text) => e.new_string(text)?,
        None => 0,
    };
    let src = bootstrap_method_source("Landroid/content/Context;", "getDatabasePath", FILE, "LL");
    let (op, regs) = if range { (0x0274, 0) } else { (0x206e, 0x10) };
    let mut m = ordinary(
        "(Landroid/content/Context;Ljava/lang/String;)Ljava/io/File;",
        2,
        2,
        &[op, 0, regs, 0x000c, 0x0011],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    let Returned::Reference(result) = execute_static(
        "java/lang/Object",
        &m,
        Some(&src),
        &[Register::Reference(ctx), Register::Reference(id)],
        Some(e),
    )?
    else {
        panic!()
    };
    Ok(result)
}
fn cached(e: &Engine, ctx: u64) -> u64 {
    let Value::Reference(id) =
        e.java_instances.values[&ctx].fields[&(IMPL.into(), "mDatabasesDir".into(), FILE.into())]
    else {
        panic!()
    };
    id
}

#[test]
fn relative_names_create_the_directory_only_and_cache_it_per_context() {
    for flags in [0, 8, 16] {
        let (mut e, _, ctx, app) = fixture(flags);
        e.mount_writable(b"/guest/app").unwrap();
        let one = call(&mut e, app, Some("a.db"), false).unwrap();
        let dir = cached(&e, ctx);
        assert_eq!(path(&e, one), "/guest/app/databases/a.db");
        assert_eq!(path(&e, dir), "/guest/app/databases");
        assert_eq!(
            newfstatat::node(&e, b"/guest/app/databases").unwrap(),
            Some(Node::Directory { permissions: 0o771 })
        );
        assert_eq!(
            newfstatat::node(&e, b"/guest/app/databases/a.db").unwrap(),
            None
        );
        let two = call(&mut e, ctx, Some("a.db"), true).unwrap();
        assert_ne!(one, two);
        assert_eq!(path(&e, one), path(&e, two));
        assert_eq!(cached(&e, ctx), dir);
    }
}
#[test]
fn absolute_names_prepare_only_the_immediate_parent_and_bypass_the_context_cache() {
    let (mut e, _, ctx, app) = fixture(0);
    e.mount_writable(b"/guest").unwrap();
    for (name, expected) in [
        ("/guest//shared/a.db", "/guest/shared/a.db"),
        ("/root.db", "/root.db"),
        ("/guest/missing/child/a", "/guest/missing/child/a"),
    ] {
        let id = call(&mut e, app, Some(name), false).unwrap();
        assert_eq!(path(&e, id), expected);
    }
    assert_eq!(cached(&e, ctx), 0);
    assert_eq!(
        newfstatat::node(&e, b"/guest/shared").unwrap(),
        Some(Node::Directory { permissions: 0o771 })
    );
    assert_eq!(newfstatat::node(&e, b"/guest/missing").unwrap(), None);
}
#[test]
fn invalid_names_raise_the_matching_guest_exceptions_in_source_order() {
    let (mut e, _, ctx, app) = fixture(0);
    e.mount_writable(b"/guest/app").unwrap();
    for (name, leaf) in [
        (None, "NullPointerException"),
        (Some(""), "StringIndexOutOfBoundsException"),
        (Some("bad/file"), "IllegalArgumentException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = call(&mut e, app, name, false) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            format!("java/lang/{leaf}")
        );
        assert_eq!(cached(&e, ctx) != 0, name == Some("bad/file"));
    }
}
#[test]
fn system_package_uses_existing_system_directory_and_unknown_mounts_stay_unknown() {
    let (mut e, pkg, ctx, _) = fixture(0);
    let name = e.new_string("android").unwrap();
    assign(
        &mut e,
        pkg,
        "android/app/LoadedApk",
        "mPackageName",
        "Ljava/lang/String;",
        Value::Reference(name),
    )
    .unwrap();
    assert!(matches!(
        call(&mut e, ctx, Some("a"), true),
        Err(Error::UnsupportedImport(_))
    ));
    e.mount_writable(b"/data/system").unwrap();
    let id = call(&mut e, ctx, Some("a"), true).unwrap();
    assert_eq!(path(&e, id), "/data/system/a");
    assert_eq!(
        newfstatat::node(&e, b"/data/system").unwrap(),
        Some(Node::DEFAULT_DIRECTORY)
    );
}
#[test]
fn read_only_parent_logs_a_warning_and_still_returns_the_path() {
    let (mut e, _, ctx, _) = fixture(0);
    e.mount_read_only(b"/guest/app", []).unwrap();
    let id = call(&mut e, ctx, Some("a"), false).unwrap();
    assert_eq!(path(&e, id), "/guest/app/databases/a");
    assert_eq!(newfstatat::node(&e, b"/guest/app/databases").unwrap(), None);
    assert!(e
        .main_log
        .records()
        .back()
        .unwrap()
        .windows(5)
        .any(|t| t == b"EROFS"));
}

#[test]
fn jni_forwards_the_database_name_through_context_wrapper() {
    use crate::java::bytecode::file_jni_tests::{argument, call as guest_call, method as lookup};
    let (mut e, _, _, app) = fixture(0);
    e.mount_writable(b"/guest/app/databases").unwrap();
    let class = e.intern_class("android/content/ContextWrapper").unwrap();
    let id = lookup(
        &mut e,
        class,
        "getDatabasePath",
        "(Ljava/lang/String;)Ljava/io/File;",
    );
    let name = e.new_string("data.db").unwrap();
    let local = guest_call(&mut e, 25, &[name]);
    let receiver = guest_call(&mut e, 25, &[app]);
    for variant in 0..3 {
        let arg = argument(&mut e, variant, local);
        let result = guest_call(&mut e, 34 + variant, &[receiver, id, arg]);
        assert_eq!(crate::jni::pending(&e), None);
        let file = crate::jni::resolve_reference(&e, result).unwrap();
        assert_eq!(path(&e, file), "/guest/app/databases/data.db");
    }
}
