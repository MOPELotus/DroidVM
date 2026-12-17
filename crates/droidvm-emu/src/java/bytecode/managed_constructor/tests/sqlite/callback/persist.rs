//! Android 16 SQLiteOpenHelper.java:391–453. Verify rollback by reopening
//! the same guest file with a fresh helper and reading its stored version.
use super::*;
use crate::java::{
    bootstrap::{new_default, sqlite_open_helper::MIGRATE},
    constructors::assign,
    file,
};
const PATH: &str = "/guest/app/databases/state.db";

fn context(e: &mut Engine) -> u64 {
    const INFO: &str = "android/content/pm/ApplicationInfo";
    const IMPL: &str = "android/app/ContextImpl";
    e.configure_display_properties(Some(420), None).unwrap();
    let info = new_default(e, INFO, "Landroid/content/pm/ApplicationInfo;").unwrap();
    let package = e.new_string("example.app").unwrap();
    assign(
        e,
        info,
        "android/content/pm/PackageItemInfo",
        "packageName",
        "Ljava/lang/String;",
        Value::Reference(package),
    )
    .unwrap();
    for (key, n) in [("uid", 10000), ("targetSdkVersion", 34)] {
        assign(e, info, INFO, key, "I", Value::Int(n)).unwrap();
    }
    let pkg = e.new_detached_code_package(info).unwrap();
    e.configure_queue_mode(
        crate::QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    e.prepare_main_looper().unwrap();
    let thread = e.new_detached_activity_thread().unwrap();
    e.configure_service_cache_slots(3).unwrap();
    let ctx = e.new_detached_context(thread, pkg, 0).unwrap();
    assign(e, ctx, IMPL, "mFlags", "I", Value::Int(16)).unwrap();
    let app = new_default(e, IMPL, "Landroid/app/Application;").unwrap();
    e.attach_application_context(app, ctx).unwrap();
    let data = instances::allocate(e, IMPL, "Ljava/io/File;").unwrap();
    let path = e.new_string("/guest/app").unwrap();
    file::initialize(e, data, path).unwrap();
    assign(
        e,
        pkg,
        "android/app/LoadedApk",
        "mCredentialProtectedDataDirFile",
        "Ljava/io/File;",
        Value::Reference(data),
    )
    .unwrap();
    app
}

fn storage(e: &mut Engine) {
    e.properties
        .test_property("debug.sqlite.journalmode", "DELETE")
        .unwrap();
    e.mount_writable(b"/guest/app").unwrap();
    e.java_methods.archive = crate::java::dex_file::sample_engine().java_methods.archive;
    e.mount_apk_snapshot("/guest/base.apk").unwrap();
    e.mount_read_only(b"/lib", []).unwrap();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let file = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/android36-public-resources.arsc"
        )
        .into()
    });
    e.install_framework_resources(loader, &std::fs::read(file).unwrap())
        .unwrap();
    e.configure_filesystem_statistics(
        "/data",
        crate::FilesystemStatistics {
            magic: 0xef53,
            block_size: 65_536,
            blocks: 1_000_000,
            free_blocks: 500_000,
            available_blocks: 400_000,
            files: 64_000,
            free_files: 60_000,
            name_length: 255,
            fragment_size: 8192,
            flags: 0,
        },
    )
    .unwrap();
}

fn helper(e: &mut Engine, app: u64, version: i32) -> u64 {
    let id = allocate(e);
    let name = e.new_string("state.db").unwrap();
    run_with_context(e, id, app, name, version, None).unwrap();
    id
}

#[test]
#[ignore = "requires tests/sqlite/build.sh and Android 36 resources.arsc"]
fn failed_upgrade_rolls_back_the_file_version_before_another_helper_opens() {
    use sha2::{Digest, Sha256};
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_concurrent_open_helper(true).unwrap();
    configure_test(&mut e);
    storage(&mut e);
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    install(&mut e, CHILD, OWNER, Some(0x10001));
    let app = context(&mut e);
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let methods = &mut Arc::make_mut(&mut class.definition).methods;
    let mut create = ordinary(CALLBACK, 2, 2, &[0x000e]);
    create.name = "onCreate".into();
    create.access_flags = 1;
    methods.push(create);
    // In the upgrade transaction, write version 77 and throw a guest NPE.
    let mut upgrade = ordinary(MIGRATE, 4, 4, &[0x0013, 77, 0x206e, 0, 1, 0x0012, 0x0027]);
    upgrade.name = "onUpgrade".into();
    upgrade.access_flags = 1;
    upgrade.code.as_mut().unwrap().outgoing = 2;
    methods.push(upgrade);
    class.source = Some(Arc::new(bootstrap_method_source(
        DB,
        "setVersion",
        "V",
        "VI",
    )));
    let first = helper(&mut e, app, 12);
    writable(&mut e, first, false).unwrap();
    let db = cached(&e, first);
    assert_eq!(version::get(&mut e, db).unwrap(), 12);
    close(&mut e, db).unwrap();
    assert_eq!(
        e.writable_root(PATH.as_bytes())
            .unwrap()
            .file_metadata(PATH.as_bytes())
            .unwrap()
            .1,
        0o660
    );
    // Android 16 sqlite3.c:68912,139666–139680. Read the on-disk user
    // version directly so a new empty database cannot mask a failed rollback.
    let header = |e: &Engine| e.writable_file_bytes(PATH).unwrap()[60..64].to_vec();
    assert_eq!(header(&e), 12_i32.to_be_bytes());
    let upgrade = helper(&mut e, app, 13);
    let err = writable(&mut e, upgrade, true).unwrap_err();
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(cached(&e, upgrade), 0);
    assert_eq!(header(&e), 12_i32.to_be_bytes());
    assert!(e.writable_file_bytes(&format!("{PATH}-journal")).is_none());
    let last = helper(&mut e, app, 12);
    writable(&mut e, last, false).unwrap();
    let db = cached(&e, last);
    assert_eq!(version::get(&mut e, db).unwrap(), 12);
    close(&mut e, db).unwrap();
}
