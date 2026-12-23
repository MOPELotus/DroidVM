//! Exercise a real javac/D8 application through the public host interface.
#[path = "lifecycle/native.rs"]
mod native;
#[path = "lifecycle/resources.rs"]
mod resources;
use droidvm_emu::{Engine, JavaStartupInputs, NativeReturn, QueueBuild};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

const PACKAGE: &str = "org.droidvm.lifecycle";
const CLASS: &str = "org/droidvm/lifecycle/ProbeApp";
const APK: &str = "/data/app/org.droidvm.lifecycle/base.apk";
const DATA: &str = "/data/user/0/org.droidvm.lifecycle";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn write_profile(apk: &Path, device: &Path, dir: &Path) -> Result<std::path::PathBuf> {
    let contract = dir.join("contract.json");
    let apk_hash = format!("{:x}", Sha256::digest(fs::read(apk)?));
    let mut dex = Vec::new();
    zip::ZipArchive::new(fs::File::open(apk)?)?
        .by_name("classes.dex")?
        .read_to_end(&mut dex)?;
    fs::write(
        &contract,
        serde_json::to_vec(&serde_json::json!({
            "schema":1,"coverage":"lifecycle","apk_sha256":apk_hash,
            "dex":"classes.dex","dex_sha256": format!("{:x}", Sha256::digest(dex)),
            "classes":[{"name":CLASS,"methods":[{"name":"publishedName",
                "descriptor":"()Ljava/lang/String;","access_flags":9,"is_static":true,"has_code":true}]}]
        }))?,
    )?;
    fs::write(
        dir.join("profile.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema":1,"package":PACKAGE,"apk_sha256":apk_hash,
            "device_sha256":format!("{:x}", Sha256::digest(fs::read(device)?))
        }))?,
    )?;
    Ok(contract)
}

fn engine(filename: impl AsRef<Path>) -> Result<Engine> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let apk = root.join("target/apks").join(filename);
    let device = root.join("device/device.json");
    let dir = tempfile::tempdir()?;
    let contract = write_profile(&apk, &device, dir.path())?;
    let mut e = Engine::from_profile(&contract, &apk, &device)?;
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)?;
    e.configure_application_uid(10_000)?;
    e.configure_debug_store_enabled(false)?;
    e.configure_display_properties(Some(420), None)?;
    e.configure_hardware_timeout(None)?;
    e.configure_service_cache_slots(3)?;
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )?;
    e.bind_java_startup(&JavaStartupInputs {
        boot_class_path: vec!["/system/framework/framework.jar".into()],
        class_path: vec![APK.into()],
        art_root: None,
        vm_version: "2.1.0".into(),
        user_name: Some("u0_a0".into()),
        os_arch: "aarch64".into(),
        os_name: "Linux".into(),
        os_version: "6.12".into(),
        icu_library_version: "76".into(),
        icu_unicode_version: "16".into(),
        icu_cldr_version: "46".into(),
        user_dir: "/".into(),
        zlib_version: "1.3".into(),
        openssl_version: "BoringSSL".into(),
        library_path: Some("/system/lib64".into()),
        runtime_properties: Some(vec!["user.language=en".into()]),
    })?;
    e.mount_read_only(b"/system/lib64", [])?;
    e.mount_apk_snapshot(APK)?;
    Ok(e)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_publishes_reflected_process_name_only_in_on_create() -> Result<()> {
    verify_publication("lifecycle.apk", 0)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn empty_resource_table_still_allows_application_startup() -> Result<()> {
    verify_publication("nores.apk", 0)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn manifest_factory_selects_loader_once_and_inherits_application_construction() -> Result<()> {
    verify_publication("factory.apk", 1)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn manifest_without_a_custom_application_uses_the_framework_default() -> Result<()> {
    let (mut e, app) = attached("default.apk")?;
    assert_eq!(e.resolve_application_class()?, "android/app/Application");
    e.call_application_on_create(app)?;
    // Reading the unused probe initializes it, but cannot have constructed it.
    assert_sequence(&mut e, 1)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_decodes_mounted_utf8_and_closes_the_reader() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    // The four-byte scalar starts in the last byte of the first decoder buffer.
    let first = format!("{}😀文", "a".repeat(8191));
    let data = format!("{first}\r\n\ndone");
    e.mount_read_only(
        b"/guest",
        [(b"text".to_vec(), std::sync::Arc::from(data.as_bytes()))],
    )?;
    let NativeReturn::Reference(line) =
        e.call_static_java(CLASS, "readGuestLines", "()Ljava/lang/String;", &[])?
    else {
        panic!("expected Java String")
    };
    assert_ne!(line, 0);
    assert_eq!(
        e.intern_string_object(line)?,
        e.intern_utf16_string(&first.encode_utf16().collect::<Vec<_>>())?
    );
    Ok(())
}

fn assert_sequence(e: &mut Engine, expected: i32) -> Result<()> {
    let NativeReturn::Int(actual) = e.call_static_java(CLASS, "sequence", "()I", &[])? else {
        panic!("expected an integer lifecycle sequence");
    };
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn text_paint_has_independent_inherited_size_and_density() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "paintState", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(10_121)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn lock_views_share_state_through_interfaces_and_concrete_methods() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "lockState", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(5)), "{result:?}");
    Ok(())
}

fn attached(filename: &str) -> Result<(Engine, u64)> {
    let (e, app, _) = published(filename)?;
    Ok((e, app))
}

fn published(filename: &str) -> Result<(Engine, u64, u64)> {
    published_with_framework(filename, None)
}

fn published_with_framework(
    filename: &str,
    framework: Option<&[u8]>,
) -> Result<(Engine, u64, u64)> {
    let mut e = engine(filename)?;
    e.prepare_main_looper()?;
    let at = e.new_detached_activity_thread()?;
    e.attach_activity_thread(at)?;
    let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, None, DATA)?;
    e.bind_apk_class_loader(loader, dex)?;
    if let Some(table) = framework {
        e.install_framework_resources(loader, table)?;
    }
    let pkg = e.bind_primary_application(at, loader)?;
    let context = e.new_detached_context(at, pkg, 0)?;
    e.configure_build_debuggable(false)?;
    e.initialize_default_instrumentation(at, pkg, context)?;
    let app = e.instantiate_package_application(pkg)?;
    e.attach_application_context(app, context)?;
    e.publish_primary_application(at, pkg, context, app)?;
    Ok((e, app, pkg))
}

fn verify_publication(filename: &str, expected_calls: i32) -> Result<()> {
    let (mut e, app) = attached(filename)?;
    assert_sequence(&mut e, 123)?;
    let read =
        |e: &mut Engine| e.call_static_java(CLASS, "publishedName", "()Ljava/lang/String;", &[]);
    assert!(matches!(read(&mut e)?, NativeReturn::Reference(0)));
    e.call_application_on_create(app)?;
    assert_sequence(&mut e, 1234)?;
    let NativeReturn::Reference(name) = read(&mut e)? else {
        panic!("expected Java String")
    };
    assert_ne!(name, 0);
    let calls = e.call_static_java("org/droidvm/lifecycle/ProbeFactory", "calls", "()I", &[])?;
    assert!(matches!(calls, NativeReturn::Int(n) if n == expected_calls));
    assert_eq!(
        e.intern_string_object(name)?,
        e.intern_utf16_string(&PACKAGE.encode_utf16().collect::<Vec<_>>())?
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn legacy_target_preserves_array_component_type_in_list_snapshot() -> Result<()> {
    verify_publication("legacy.apk", 0)
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn editors_are_independent_and_staged_preferences_are_private() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    e.mount_writable(format!("{DATA}/shared_prefs").as_bytes())?;
    let value = e.call_instance_java(CLASS, "stagePreferences", "()I", app, &[])?;
    assert!(matches!(value, NativeReturn::Int(0)));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_commit_updates_the_loaded_preferences_and_the_xml_file() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    let dir = format!("{DATA}/shared_prefs");
    e.mount_writable(dir.as_bytes())?;
    let value = e.call_instance_java(CLASS, "commitPreferences", "()I", app, &[])?;
    assert!(matches!(value, NativeReturn::Int(0)));
    let path = format!("{dir}/probe.xml");
    let bytes = e.writable_file_bytes(&path).expect("guest preference file");
    let document = roxmltree::Document::parse(std::str::from_utf8(&bytes)?)?;
    let root = document.root_element();
    assert!(root.has_tag_name("map"));
    let elements: Vec<_> = root
        .children()
        .filter(roxmltree::Node::is_element)
        .collect();
    assert_eq!(elements.len(), 1);
    assert!(elements[0].has_tag_name("string"));
    assert_eq!(elements[0].attribute("name"), Some("name"));
    assert_eq!(elements[0].text(), Some(PACKAGE));
    assert_eq!(e.writable_file_bytes(&format!("{path}.bak")), None);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_apply_is_visible_before_queued_xml_writes_run() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    let dir = format!("{DATA}/shared_prefs");
    e.mount_writable(dir.as_bytes())?;
    let value = e.call_instance_java(CLASS, "applyPreferences", "()Z", app, &[])?;
    assert!(matches!(value, NativeReturn::Boolean(true)));
    let path = format!("{dir}/delayed.xml");
    assert_eq!(e.writable_file_bytes(&path), None);
    e.drain_guest_preference_writes()?;
    let bytes = e.writable_file_bytes(&path).expect("queued XML");
    let document = roxmltree::Document::parse(std::str::from_utf8(&bytes)?)?;
    let node = document.root_element().first_element_child().unwrap();
    assert!(node.has_tag_name("boolean"));
    assert_eq!(node.attribute("name"), Some("visible"));
    assert_eq!(node.attribute("value"), Some("true"));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn detached_provider_has_one_local_transport_and_no_context() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let before = e.registered_native_bytes();
    let result = e.call_instance_java(CLASS, "detachedProvider", "()Z", app, &[])?;
    assert!(matches!(result, NativeReturn::Boolean(true)));
    assert_eq!(e.registered_native_bytes(), before + 500);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn selected_factory_constructs_providers_through_the_package_loader() -> Result<()> {
    for (file, expected) in [("lifecycle.apk", 0), ("factory.apk", 2)] {
        let (mut e, _, pkg) = published(file)?;
        let name = "org.droidvm.library.LibraryProvider";
        let a = e.instantiate_package_provider(pkg, name)?;
        let b = e.instantiate_package_provider(pkg, name)?;
        assert_ne!(a, b);
        let calls = e.call_static_java(
            "org/droidvm/lifecycle/ProbeFactory",
            "providers",
            "()I",
            &[],
        )?;
        assert!(matches!(calls, NativeReturn::Int(n) if n == expected));
        assert_sequence(&mut e, 123)?;
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_provider_override_delegates_to_framework_once_per_call() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.bind_cached_service_index("appops", 1)?;
    e.register_missing_cached_service("appops")?;
    let result = e.call_instance_java(CLASS, "attachProbe", "()Z", app, &[])?;
    assert!(matches!(result, NativeReturn::Boolean(true)));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn manifest_provider_observes_published_application_before_its_callback() -> Result<()> {
    let (mut e, app, pkg) = published("provider.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    e.configure_use_round_icon(false)?;
    e.bind_cached_service_index("appops", 1)?;
    e.register_missing_cached_service("appops")?;
    let entries = e.primary_process_providers()?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "org.droidvm.library.LibraryProvider");
    let providers = e.call_primary_provider_callbacks(pkg)?;
    assert_eq!(providers.len(), 1);
    let observed = e.call_static_java(
        "org/droidvm/lifecycle/ProbeProvider",
        "observed",
        "()Z",
        &[],
    )?;
    assert!(matches!(observed, NativeReturn::Boolean(true)));
    assert_sequence(&mut e, 123)?;
    e.call_application_on_create(app)?;
    assert_sequence(&mut e, 1234)?;
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and tests/apks/check-sdk36.sh first"]
fn context_get_string_selects_the_application_label() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut zip = zip::ZipArchive::new(fs::File::open(root.join("target/apks/lifecycle.apk"))?)?;
    let (refs, _) = droidvm_apk::resources::application(&mut zip, PACKAGE)?;
    let (mut e, app) = attached("lifecycle.apk")?;
    let result = e.call_instance_java(
        CLASS,
        "readAppString",
        "(I)Ljava/lang/String;",
        app,
        &[droidvm_emu::NativeArgument::Int(refs.label as i32)],
    )?;
    let NativeReturn::Reference(value) = result else {
        panic!("expected Java String")
    };
    assert_eq!(
        e.intern_string_object(value)?,
        e.intern_utf16_string(&"DroidVM lifecycle probe".encode_utf16().collect::<Vec<_>>())?
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_cache_resolves_missing_children_within_the_mount() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let root = format!("{DATA}/cache");
    e.mount_writable(root.as_bytes())?;
    let NativeReturn::Reference(path) =
        e.call_instance_java(CLASS, "canonicalCache", "()Ljava/lang/String;", app, &[])?
    else {
        panic!("expected guest path string")
    };
    let expected = format!("{root}/reports").encode_utf16().collect::<Vec<_>>();
    assert_eq!(
        e.intern_string_object(path)?,
        e.intern_utf16_string(&expected)?
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_long_preference_round_trips_the_minimum_signed_value() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    let root = format!("{DATA}/shared_prefs");
    e.mount_writable(root.as_bytes())?;
    let value = e.call_instance_java(CLASS, "saveLong", "()J", app, &[])?;
    assert!(matches!(value, NativeReturn::Long(i64::MIN)));
    let bytes = e
        .writable_file_bytes(&format!("{root}/wide.xml"))
        .expect("guest preferences");
    let xml = roxmltree::Document::parse(std::str::from_utf8(&bytes)?)?;
    let entry = xml
        .root_element()
        .first_element_child()
        .expect("long entry");
    assert!(entry.has_tag_name("long"));
    assert_eq!(entry.attribute("name"), Some("key"));
    assert_eq!(entry.attribute("value"), Some("-9223372036854775808"));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and tests/apks/check-sdk36.sh first"]
fn guest_theme_follows_primary_color_into_the_sdk_table() -> Result<()> {
    use droidvm_apk::resources::{framework, DefaultValue};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let table = framework(&fs::read(
        root.join("target/android36-public-resources.arsc"),
    )?)?;
    // Android 16 Theme.DeviceDefault resolves colorPrimary to the dark palette.
    let entry = table.directory.entry(0x0106_0028).expect("primary color");
    let Some(DefaultValue::Simple { data, .. }) = entry.default else {
        panic!("expected SDK color literal")
    };
    let (mut e, app) = attached("lifecycle.apk")?;
    let color = e.call_instance_java(CLASS, "primaryColor", "()I", app, &[])?;
    assert!(matches!(color, NativeReturn::Int(value) if value == data as i32));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn foreground_service_rejects_null_and_implicit_intents_in_guest_code() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let result = e.call_instance_java(CLASS, "validateServices", "()I", app, &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_local_binder_keeps_its_owner_and_guest_service_cache_identity() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let result = e.call_instance_java(CLASS, "validateBinder", "()I", app, &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    let NativeReturn::Reference(binder) =
        e.call_instance_java(CLASS, "asBinder", "()Landroid/os/IBinder;", app, &[])?
    else {
        panic!("expected a local Binder")
    };
    let name = e.new_string("example.local")?;
    e.init_binder_service_cache(&[(name, binder)])?;
    let key = e.new_string("example.local")?;
    assert_eq!(e.service_manager_get_service(key)?, binder);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn sqlite_helpers_check_the_version_without_opening_a_database() -> Result<()> {
    for concurrent in [false, true] {
        let (mut e, app) = attached("lifecycle.apk")?;
        e.configure_concurrent_open_helper(concurrent)?;
        e.mount_writable(DATA.as_bytes())?;
        let result = e.call_instance_java(CLASS, "databaseHelpers", "()I", app, &[])?;
        assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
        assert_eq!(
            e.writable_directory_permissions(&format!("{DATA}/databases")),
            None
        );
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn sqlite_database_path_sets_permissions_only_on_new_directories() -> Result<()> {
    let dir = format!("{DATA}/databases");
    let path = format!("{dir}/probe.db");
    for existing in [false, true] {
        let (mut e, app) = attached("lifecycle.apk")?;
        e.mount_writable(DATA.as_bytes())?;
        if existing {
            e.seed_writable_directory(&dir)?;
        }
        let NativeReturn::Reference(id) =
            e.call_instance_java(CLASS, "databasePath", "()Ljava/lang/String;", app, &[])?
        else {
            panic!("expected guest database path")
        };
        assert_eq!(
            e.intern_string_object(id)?,
            e.intern_utf16_string(&path.encode_utf16().collect::<Vec<_>>())?
        );
        let expected = if existing { 0o700 } else { 0o771 };
        assert_eq!(e.writable_directory_permissions(&dir), Some(expected));
        assert_eq!(e.writable_file_bytes(&path), None);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_posts_immediate_and_delayed_callbacks_without_running_a_frame() -> Result<()> {
    use std::time::Duration;
    let (mut e, _) = attached("lifecycle.apk")?;
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))?;
    e.configure_choreographer_properties(Some(false), None, None)?;
    e.configure_choreographer_timing(60.0, 1)?;
    e.configure_perfetto_sdk_tracing_v2(false)?;
    e.configure_message_queue_tail_tracking(true)?;
    let result = e.call_static_java(CLASS, "postFrames", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    assert_eq!(e.next_perfetto_flow_id()?, 3);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_activity_manager_is_cached_without_a_remote_service() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    configure_ipc_cache(&mut e)?;
    e.bind_activity_service(0)?;
    let result = e.call_instance_java(CLASS, "cachedActivityManager", "()I", app, &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

const MANAGER: &str = "org/droidvm/lifecycle/ProbeActivityManager";

fn configure_ipc_cache(e: &mut Engine) -> Result<()> {
    e.configure_ipc_cache_flags(droidvm_emu::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })?;
    Ok(())
}

fn with_local_activity_manager(apk: &str) -> Result<(Engine, u64)> {
    let (mut e, app) = attached(apk)?;
    configure_ipc_cache(&mut e)?;
    let NativeReturn::Reference(binder) =
        e.call_static_java(MANAGER, "create", "()Landroid/os/IBinder;", &[])?
    else {
        panic!()
    };
    let activity = e.new_string("activity")?;
    e.init_binder_service_cache(&[(activity, binder)])?;
    Ok((e, app))
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn foreground_launch_calls_the_bound_dex_activity_manager() -> Result<()> {
    let (mut e, app) = with_local_activity_manager("lifecycle.apk")?;
    let result = e.call_static_java(
        MANAGER,
        "request",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn foreground_service_records_same_package_starts_and_rejects_denials() -> Result<()> {
    use droidvm_emu::NativeArgument::Reference;
    for name in ["!", "!!", "?", PACKAGE] {
        let (mut e, app) = with_local_activity_manager("lifecycle.apk")?;
        let package = e.new_string(name)?;
        let result = e.call_static_java(
            MANAGER,
            "returnPackage",
            "(Landroid/content/Context;Ljava/lang/String;)I",
            &[Reference(app), Reference(package)],
        )?;
        assert!(matches!(result, NativeReturn::Int(0)), "{name}: {result:?}");
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn receiver_registration_reuses_the_dispatcher_and_checks_the_dex_reply() -> Result<()> {
    use droidvm_emu::NativeArgument::{Boolean, Reference};
    for sticky in [false, true] {
        // ProbeApp overrides equals. Use the framework Application so the
        // dispatcher can use identity keys without invoking a DEX override.
        let (mut e, app) = with_local_activity_manager("default.apk")?;
        let result = e.call_static_java(
            MANAGER,
            "register",
            "(Landroid/content/Context;Z)I",
            &[Reference(app), Boolean(sticky)],
        );
        if sticky {
            assert!(
                matches!(&result,Err(droidvm_emu::Error::JavaLinkingUnavailable(reason)) if reason.contains("sticky Intent")),
                "{result:?}"
            );
        } else {
            assert!(matches!(result?, NativeReturn::Int(2)));
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn receiver_dispatchers_keep_their_identity_across_map_growth() -> Result<()> {
    let (mut e, app) = with_local_activity_manager("default.apk")?;
    let result = e.call_static_java(
        MANAGER,
        "growRegistrations",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn intent_filter_interns_only_distinct_data_schemes_before_registration() -> Result<()> {
    use droidvm_emu::NativeArgument::Reference;
    let (mut e, app) = with_local_activity_manager("default.apk")?;
    let scheme = e.new_string("package")?;
    let result = e.call_static_java(
        MANAGER,
        "schemes",
        "(Landroid/content/Context;Ljava/lang/String;)I",
        &[Reference(app), Reference(scheme)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn background_service_forwards_the_mode_and_catches_its_policy_denial() -> Result<()> {
    let (mut e, app) = with_local_activity_manager("lifecycle.apk")?;
    let result = e.call_static_java(
        MANAGER,
        "startBackground",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn registration_overloads_forward_flags_and_permission_and_bind_the_scheduler() -> Result<()> {
    let (mut e, app) = with_local_activity_manager("default.apk")?;
    let result = e.call_static_java(
        MANAGER,
        "registerOptions",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn public_object_method_resolves_the_override_on_a_private_dex_class() -> Result<()> {
    let (mut e, _) = attached("default.apk")?;
    let result = e.call_static_java(MANAGER, "receiverText", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dispatcher_validation_uses_the_guest_receiver_text_and_keeps_the_original_handler() -> Result<()>
{
    let (mut e, app) = with_local_activity_manager("default.apk")?;
    let result = e.call_static_java(
        MANAGER,
        "rejectChangedHandler",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

fn explicit_stickies() -> droidvm_emu::broadcast::registry::StickyActions {
    droidvm_emu::broadcast::registry::StickyActions {
        all_users: std::collections::HashSet::new(),
        current_user: std::collections::HashSet::new(),
    }
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn local_service_resolves_the_binder_and_keeps_filter_snapshots() -> Result<()> {
    use droidvm_emu::NativeArgument::Reference;
    let (mut e, app) = attached("default.apk")?;
    e.configure_ipc_cache_flags(droidvm_emu::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })?;
    assert!(e.local_broadcast_registry().is_none());
    let mut sticky = explicit_stickies();
    sticky.current_user.insert(
        "android.intent.action.BATTERY_CHANGED"
            .encode_utf16()
            .collect(),
    );
    let binder = e.install_local_broadcast_service(true, sticky)?;
    assert!(e
        .install_local_broadcast_service(true, explicit_stickies())
        .is_err());
    let key = e.new_string("activity")?;
    assert_eq!(e.service_manager_get_service(key)?, binder);
    assert_eq!(e.activity_manager_service()?, binder);
    let mut register = |action: &str| {
        let name = e.new_string(action).unwrap();
        e.call_static_java(
            MANAGER,
            "registerLocal",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[Reference(app), Reference(name)],
        )
    };
    for (action, why) in [
        (
            "android.intent.action.BATTERY_CHANGED",
            "StickyMatchRequired",
        ),
        ("custom", "MissingProtection"),
    ] {
        let result = register(action);
        assert!(
            matches!(&result, Err(droidvm_emu::Error::JavaLinkingUnavailable(reason)) if reason.contains(why)),
            "{result:?}"
        );
    }
    let action = "android.intent.action.CONFIGURATION_CHANGED";
    assert!(matches!(register(action)?, NativeReturn::Reference(0)));
    let registry = e.local_broadcast_registry().unwrap();
    assert_eq!(registry.receiver_count(), 1);
    let entries: Vec<_> = registry
        .filters(&action.encode_utf16().collect::<Vec<_>>())
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].1.actions.len(), 1);
    assert_eq!(
        entries[0].1.flags,
        droidvm_emu::broadcast::RECEIVER_EXPORTED
    );
    assert_eq!(
        registry
            .filters(
                &"android.intent.action.LOCALE_CHANGED"
                    .encode_utf16()
                    .collect::<Vec<_>>()
            )
            .count(),
        0
    );
    let result = e.call_static_java(
        MANAGER,
        "request",
        "(Landroid/content/Context;)I",
        &[Reference(app)],
    );
    assert!(
        matches!(&result,Err(droidvm_emu::Error::JavaLinkingUnavailable(reason)) if reason.contains("local startService requires unresolved service handling")),
        "{result:?}"
    );
    e.call_static_java(
        MANAGER,
        "clearOwner",
        "(Landroid/os/IBinder;)V",
        &[Reference(binder)],
    )?;
    let action = e.new_string("android.intent.action.LOCALE_CHANGED")?;
    let result = e.call_static_java(
        MANAGER,
        "registerLocal",
        "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
        &[Reference(app), Reference(action)],
    );
    assert!(
        matches!(result, Err(droidvm_emu::Error::InvalidJavaObject(_))),
        "{result:?}"
    );
    assert_eq!(e.local_broadcast_registry().unwrap().receiver_count(), 1);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn installing_a_local_registry_cannot_displace_a_dex_activity_service() -> Result<()> {
    let (mut e, _) = with_local_activity_manager("default.apk")?;
    let original = e.activity_manager_service()?;
    assert!(e
        .install_local_broadcast_service(true, explicit_stickies())
        .is_err());
    assert!(e.local_broadcast_registry().is_none());
    assert_eq!(e.activity_manager_service()?, original);
    Ok(())
}

fn service_fixture() -> Result<(Engine, u64)> {
    let (mut e, app) = attached("service.apk")?;
    e.configure_ipc_cache_flags(droidvm_emu::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })?;
    e.install_local_broadcast_service(true, explicit_stickies())?;
    Ok((e, app))
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn local_service_checks_user_and_component_before_start_policy() -> Result<()> {
    use droidvm_emu::{Error, NativeArgument::Reference};
    for unlocked in [None, Some(false), Some(true)] {
        let (mut e, app) = service_fixture()?;
        if let Some(value) = unlocked {
            e.configure_guest_user_unlocking_or_unlocked(value)?;
        }
        let result = e.call_static_java(
            MANAGER,
            "request",
            "(Landroid/content/Context;)I",
            &[Reference(app)],
        );
        let matches_expected = match unlocked {
            None => {
                matches!(&result,Err(Error::DeviceProfile(msg)) if msg.contains("missing guest user unlock state"))
            }
            Some(false) => {
                matches!(&result,Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("unresolved service handling"))
            }
            Some(true) => {
                matches!(&result,Err(Error::DeviceProfile(msg)) if msg.contains("missing guest service launch policy for org.droidvm.lifecycle.ProbeService"))
            }
        };
        assert!(matches_expected, "{result:?}");
    }
    Ok(())
}

fn start_policy(
    op: droidvm_emu::service_start::StartOp,
) -> droidvm_emu::service_start::StartPolicy {
    use droidvm_emu::service_start::{CallerState, StartPolicy};
    StartPolicy {
        caller: CallerState {
            uid: 10000,
            package: PACKAGE.into(),
            process_state: 2,
            uid_state: 2,
            uid_active: true,
            background_sched_group: false,
            user_exists: true,
        },
        service: format!("{PACKAGE}.ProbeService"),
        alias_count: 0,
        intent_firewall_service_rules: 0,
        start_foreground_op: op,
        package_frozen: false,
        permissions_review_required: false,
        process_memory: None,
        start_operation: None,
        statsd_queue_depth: None,
        battery_stats_handler: None,
        user_started: None,
        component_use: None,
        pending_finish_attach: None,
        service_execution: None,
    }
}

fn start_probe(e: &mut Engine, app: u64) -> std::result::Result<NativeReturn, droidvm_emu::Error> {
    e.call_static_java(
        MANAGER,
        "request",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn local_service_start_is_pending_without_delivery_or_a_success_reply() -> Result<()> {
    use droidvm_emu::{service_start::StartOp, Error};
    for op in [StartOp::Allowed, StartOp::Default] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        let mut wrong = start_policy(op);
        wrong.caller.uid += 1;
        assert!(e.configure_local_service_start(wrong).is_err());
        e.configure_local_service_start(start_policy(op))?;
        assert!(e.configure_local_service_start(start_policy(op)).is_err());
        assert!(e.pending_service_start().is_none());
        let result = start_probe(&mut e, app);
        assert!(
            matches!(&result,Err(Error::DeviceProfile(reason)) if reason.contains("missing guest process stats memory factor after pendingStarts")),
            "{result:?}"
        );
        let pending = e.pending_service_start().unwrap();
        assert!(pending.stats.is_none());
        assert!(pending.start_requested && pending.foreground_required && !pending.delayed_stop);
        assert_eq!(pending.service, start_policy(op).service);
        assert_ne!(pending.service_info, 0);
        assert_eq!(pending.item.id, 1);
        assert_ne!(pending.item.intent, 0);
        assert_eq!(
            pending.item.caller,
            *e.local_broadcast_registry().unwrap().process()
        );
        assert_eq!(pending.item.calling_process_state, 2);
        assert!(!pending.item.task_removed);
        assert_eq!(pending.item.delivery_count, 0);
        assert_eq!(pending.item.done_executing_count, 0);
        assert_eq!(pending.item.delivered_time, 0);
        let first = pending.item.intent;
        let again = start_probe(&mut e, app);
        assert!(
            matches!(&again,Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("previous pending start")),
            "{again:?}"
        );
        assert_eq!(e.pending_service_start().unwrap().item.intent, first);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn local_service_policy_never_queues_an_unchecked_start() -> Result<()> {
    use droidvm_emu::{service_start::StartOp, Error};
    let allowed = start_policy(StartOp::Allowed);
    let mut other = allowed.clone();
    other.service.push_str("$Other");
    let mut background = allowed.clone();
    background.caller.uid_state = 10;
    let mut frozen = allowed.clone();
    frozen.package_frozen = true;
    let mut review = allowed.clone();
    review.permissions_review_required = true;
    let mut aliases = allowed.clone();
    aliases.alias_count = 1;
    let mut firewall = allowed.clone();
    firewall.intent_firewall_service_rules = 1;
    for policy in [
        other,
        background,
        frozen,
        review,
        aliases,
        firewall,
        start_policy(StartOp::Ignored),
        start_policy(StartOp::Errored),
    ] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        let op = policy.start_foreground_op;
        e.configure_local_service_start(policy)?;
        if matches!(op, StartOp::Errored) {
            let result = e.call_static_java(
                MANAGER,
                "deniedByAppOps",
                "(Landroid/content/Context;)Z",
                &[droidvm_emu::NativeArgument::Reference(app)],
            )?;
            assert!(matches!(result, NativeReturn::Boolean(true)));
        } else {
            let result = start_probe(&mut e, app);
            assert!(
                matches!(
                    &result,
                    Err(Error::JavaLinkingUnavailable(_) | Error::DeviceProfile(_))
                ),
                "{result:?}"
            );
        }
        assert!(e.pending_service_start().is_none());
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn first_service_tracker_accounts_the_foreground_period_before_app_ops() -> Result<()> {
    use droidvm_emu::{
        service_start::{MemoryPressure, ProcessMemory, StartOp},
        Error,
    };
    for (memory, factor) in [
        (ProcessMemory::Unset {}, 0),
        (
            ProcessMemory::Measured {
                pressure: MemoryPressure::Low,
                screen_on: true,
            },
            6,
        ),
    ] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        let mut policy = start_policy(StartOp::Allowed);
        policy.process_memory = Some(memory);
        e.configure_local_service_start(policy)?;
        let result = start_probe(&mut e, app);
        assert!(
            matches!(&result,Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("AppOps.startOperation after pendingStarts and process stats")),
            "{result:?}"
        );
        let pending = e.pending_service_start().unwrap();
        assert!(pending.operation.is_none());
        let stats = pending.stats.as_ref().unwrap();
        assert!(stats.started.is_none());
        assert_eq!(stats.process_started_services, 0);
        assert_eq!(stats.version_code, 1);
        assert_eq!(stats.process_active_services, 1);
        for period in [stats.foreground, stats.running] {
            assert_eq!(period.count, 1);
            assert_eq!(period.memory_factor, factor);
            assert!(period.since_uptime_ms >= pending.last_activity_uptime_ms);
        }
        assert_eq!(
            stats.running.since_uptime_ms,
            stats.foreground.since_uptime_ms
        );
        assert_eq!(pending.item.delivery_count, 0);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/sqlite/build.sh, tests/apks/check-sdk36.sh and tests/apks/build.sh first"]
fn raw_query_exposes_guest_rows_types_and_bindings_through_cursor() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let table = fs::read(root.join("android36-public-resources.arsc"))?;
    let library = fs::read(root.join("sqlite/libdroidvm_sqlite.so"))?;
    let (mut e, app, _) = published_with_framework("lifecycle.apk", Some(&table))?;
    e.install_sqlite_library(&library, &Sha256::digest(&library).into())?;
    e.configure_concurrent_open_helper(false)?;
    e.configure_sqlite_compatibility_wal_flags(None)?;
    e.configure_android_log(PACKAGE, Some(4))?;
    e.configure_java_format_locale("US")?;
    e.configure_database_trace_enabled(false)?;
    configure_ipc_cache(&mut e)?;
    for method in ["checkRows", "checkTypes", "checkBindings", "checkExec"] {
        let result = e.call_static_java(
            "org/droidvm/lifecycle/ProbeCursor",
            method,
            "(Landroid/content/Context;)I",
            &[droidvm_emu::NativeArgument::Reference(app)],
        )?;
        assert!(
            matches!(result, NativeReturn::Int(0)),
            "{method} returned {result:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn handler_cancellation_only_dispatches_surviving_messages() -> Result<()> {
    use std::time::Duration;
    const PROBE: &str = "org/droidvm/lifecycle/ProbeHandler";
    let (mut e, _) = attached("lifecycle.apk")?;
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))?;
    e.configure_perfetto_sdk_tracing_v2(false)?;
    e.configure_message_queue_tail_tracking(true)?;
    let result = e.call_static_java(PROBE, "cancel", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    assert!(e.dispatch_one_due_message()?);
    let result = e.call_static_java(PROBE, "trace", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(3)), "{result:?}");
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(49))?;
    assert!(!e.dispatch_one_due_message()?);
    Ok(())
}

fn creation_inputs(e: &mut Engine) -> Result<()> {
    use std::time::Duration;
    e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    e.configure_message_queue_tail_tracking(true)?;
    e.configure_perfetto_sdk_tracing_v2(false)?;
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn client_create_service_schedules_only_the_explicit_message() -> Result<()> {
    use droidvm_emu::Error;
    let (mut e, app) = attached("service.apk")?;
    creation_inputs(&mut e)?;
    let info = e.new_bound_service_info("org.droidvm.lifecycle.ProbeService")?;
    let token = e.new_local_binder(0)?;
    assert!(
        matches!(e.schedule_create_service(token,info,0,2),Err(Error::DeviceProfile(msg)) if msg.contains("activity manager trace"))
    );
    e.configure_activity_manager_trace_enabled(false)?;
    let desc = e.new_string("example.interface")?;
    let not_token = e.new_local_binder(desc)?;
    for (bad_token, bad_info, compat, state) in [
        (0, info, 0, 2),
        (not_token, info, 0, 2),
        (app, info, 0, 2),
        (token, app, 0, 2),
        (token, info, app, 2),
        (token, info, 0, 3),
    ] {
        assert!(e
            .schedule_create_service(bad_token, bad_info, compat, state)
            .is_err());
    }
    assert_eq!(e.take_due_looper_message()?, None);
    let msg = e.schedule_create_service(token, info, 0, 2)?;
    assert_ne!(msg, 0);
    assert_eq!(e.take_due_looper_message()?, Some(msg));
    assert_eq!(e.take_due_looper_message()?, None);
    assert!(e.pending_service_start().is_none());
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn client_scheduling_does_not_move_a_server_start_to_delivered() -> Result<()> {
    use droidvm_emu::service_start::StartOp;
    let (mut e, app) = service_fixture()?;
    creation_inputs(&mut e)?;
    e.configure_activity_manager_trace_enabled(false)?;
    e.configure_local_service_start(start_policy(StartOp::Allowed))?;
    assert!(start_probe(&mut e, app).is_err());
    let pending = e.pending_service_start().unwrap();
    let original = (pending.service_info, pending.item.intent);
    assert_eq!(e.take_due_looper_message()?, None);
    let token = e.new_local_binder(0)?;
    let info = e.new_bound_service_info("org.droidvm.lifecycle.ProbeService")?;
    let msg = e.schedule_create_service(token, info, 0, 2)?;
    assert_eq!(e.take_due_looper_message()?, Some(msg));
    let pending = e.pending_service_start().unwrap();
    assert_eq!(original, (pending.service_info, pending.item.intent));
    assert_eq!(pending.item.delivery_count, 0);
    assert_eq!(e.take_due_looper_message()?, None);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn enabled_activity_manager_trace_requires_recording_before_create_service() -> Result<()> {
    let (mut e, _) = attached("service.apk")?;
    creation_inputs(&mut e)?;
    e.configure_activity_manager_trace_enabled(true)?;
    let token = e.new_local_binder(0)?;
    let info = e.new_bound_service_info("org.droidvm.lifecycle.ProbeService")?;
    let result = e.schedule_create_service(token, info, 0, 2);
    assert!(
        matches!(&result,Err(droidvm_emu::Error::JavaLinkingUnavailable(msg)) if msg.contains("Trace.instant")),
        "{result:?}"
    );
    assert_eq!(e.take_due_looper_message()?, None);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn create_service_refuses_a_separate_worker_process() -> Result<()> {
    let (mut e, _) = attached("provider.apk")?;
    creation_inputs(&mut e)?;
    e.configure_activity_manager_trace_enabled(false)?;
    let info = e.new_bound_service_info("org.droidvm.lifecycle.ProbeService")?;
    let token = e.new_local_binder(0)?;
    assert!(matches!(
        e.schedule_create_service(token, info, 0, 2),
        Err(droidvm_emu::Error::InvalidJavaObject(_))
    ));
    assert_eq!(e.take_due_looper_message()?, None);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn handler_posts_keep_guest_deadlines_and_preserve_supplied_messages() -> Result<()> {
    use std::time::Duration;
    const PROBE: &str = "org/droidvm/lifecycle/ProbeHandler";
    let (mut e, _) = attached("lifecycle.apk")?;
    let set_clock =
        |e: &mut Engine, ms| e.configure_clock(Duration::from_secs(300), Duration::from_millis(ms));
    set_clock(&mut e, 42)?;
    e.configure_perfetto_sdk_tracing_v2(false)?;
    e.configure_message_queue_tail_tracking(true)?;
    let NativeReturn::Reference(front) =
        e.call_static_java(PROBE, "schedule", "()Landroid/os/Message;", &[])?
    else {
        panic!("unexpected schedule result")
    };
    assert_ne!(front, 0);
    assert_eq!(e.take_due_looper_message()?, Some(front));
    let first = e.take_due_looper_message()?.unwrap();
    let second = e.take_due_looper_message()?.unwrap();
    assert_ne!(first, second);
    assert_eq!(e.take_due_looper_message()?, None);
    set_clock(&mut e, 49)?;
    assert_eq!(e.take_due_looper_message()?, None);
    for ms in [50, 51] {
        set_clock(&mut e, ms)?;
        assert!(e.take_due_looper_message()?.is_some());
        assert_eq!(e.take_due_looper_message()?, None);
    }
    let result = e.call_static_java(PROBE, "sendAgain", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    assert!(e.take_due_looper_message()?.is_some());
    assert_eq!(e.take_due_looper_message()?, None);
    Ok(())
}

fn app_ops_policy() -> droidvm_emu::service_start::StartOperationPolicy {
    use droidvm_emu::service_start::{StartOp, StartOperationPolicy};
    StartOperationPolicy {
        uid_mode: StartOp::Allowed,
        package_mode: StartOp::Default,
        restricted: false,
        uid_state: 200,
        active_watchers: 0,
        started_watchers: 0,
        unfinished_starts: 0,
    }
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn service_app_ops_uses_second_snapshot_and_keeps_request_pending() -> Result<()> {
    use droidvm_emu::service_start::{OperationOutcome, ProcessMemory, StartOp};
    use std::time::Duration;
    for (uid_mode, package_mode, restricted) in [
        (StartOp::Allowed, StartOp::Default, false),
        (StartOp::Allowed, StartOp::Allowed, true),
        (StartOp::Default, StartOp::Ignored, false),
        (StartOp::Errored, StartOp::Allowed, true),
        (StartOp::Allowed, StartOp::Ignored, false),
    ] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))?;
        let mut policy = start_policy(StartOp::Default);
        policy.process_memory = Some(ProcessMemory::Unset {});
        let mut operation = app_ops_policy();
        operation.uid_mode = uid_mode;
        operation.package_mode = package_mode;
        operation.restricted = restricted;
        policy.start_operation = Some(operation);
        e.configure_local_service_start(policy)?;
        let result = start_probe(&mut e, app);
        assert!(
            matches!(&result, Err(droidvm_emu::Error::JavaLinkingUnavailable(_))),
            "{result:?}"
        );
        let pending = e.pending_service_start().unwrap();
        // ActiveServices does not branch on the returned AppOps mode.
        let stats = pending.stats.as_ref().unwrap();
        let started = stats.started.unwrap();
        assert_eq!(started.memory_factor, 0);
        assert_eq!(started.since_uptime_ms, 42);
        assert_eq!(started.count, 1);
        assert_eq!(stats.process_started_services, 1);
        assert_eq!(stats.process_active_services, 1);
        assert_eq!(stats.running.count, 1);
        assert!(!pending.call_start);
        assert!(pending.statsd.is_none());
        assert_eq!(pending.item.delivery_count, 0);
        let event = pending.operation.unwrap();
        assert_eq!(event.uid_state, 200);
        assert_eq!(event.wall_time_ms, 123_000);
        match (uid_mode, package_mode, restricted) {
            (StartOp::Errored, _, _) => assert!(matches!(
                event.outcome,
                OperationOutcome::Rejected {
                    mode: StartOp::Errored
                }
            )),
            (StartOp::Allowed, StartOp::Ignored, _) => assert!(matches!(
                event.outcome,
                OperationOutcome::Rejected {
                    mode: StartOp::Ignored
                }
            )),
            (_, _, true) => assert!(matches!(
                event.outcome,
                OperationOutcome::Paused {
                    elapsed_realtime_ms: 42
                }
            )),
            _ => assert!(matches!(
                event.outcome,
                OperationOutcome::Started {
                    elapsed_realtime_ms: 42
                }
            )),
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn service_app_ops_stops_before_unknown_accounting() -> Result<()> {
    use droidvm_emu::service_start::{ProcessMemory, StartOp};
    let input = serde_json::json!({"uid_mode":"allowed","package_mode":"default","restricted":false,
        "uid_state":200,"active_watchers":0,"started_watchers":0,"unfinished_starts":0});
    for field in input.as_object().unwrap().keys() {
        let mut incomplete = input.clone();
        incomplete.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<droidvm_emu::service_start::StartOperationPolicy>(incomplete)
                .is_err(),
            "{field}"
        );
    }
    for field in [
        "uid_state",
        "active_watchers",
        "started_watchers",
        "unfinished_starts",
    ] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        let mut policy = start_policy(StartOp::Allowed);
        policy.process_memory = Some(ProcessMemory::Unset {});
        let mut other = input.clone();
        other[field] = 1.into();
        policy.start_operation = Some(serde_json::from_value(other)?);
        e.configure_local_service_start(policy)?;
        let result = start_probe(&mut e, app);
        assert!(
            matches!(&result,Err(droidvm_emu::Error::JavaLinkingUnavailable(reason)) if reason.contains("AppOps")),
            "{result:?}"
        );
        let pending = e.pending_service_start().unwrap();
        assert!(pending.operation.is_none());
        let stats = pending.stats.as_ref().unwrap();
        assert!(stats.started.is_none());
        assert_eq!(stats.process_started_services, 0);
    }
    Ok(())
}

const PROBE_SERVICE: &str = "org/droidvm/lifecycle/ProbeService";

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_service_constructor_runs_the_framework_chain_on_each_receiver() -> Result<()> {
    let (mut e, _) = attached("service.apk")?;
    let mut last = None;
    for count in 1..=2 {
        let NativeReturn::Reference(id) = e.call_static_java(
            PROBE_SERVICE,
            "create",
            "()Lorg/droidvm/lifecycle/ProbeService;",
            &[],
        )?
        else {
            panic!("expected a Service")
        };
        assert_ne!(id, 0);
        assert_ne!(last, Some(id));
        last = Some(id);
        assert!(
            matches!(e.call_static_java(PROBE_SERVICE,"constructed","()I",&[])?,NativeReturn::Int(n) if n==count)
        );
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn selected_service_factory_receives_the_original_name_and_null_create_intent() -> Result<()> {
    for (apk, overridden) in [("factory.apk", true), ("default.apk", false)] {
        let (mut e, _, package) = published(apk)?;
        let name = e.new_string("org.droidvm.lifecycle.ProbeService")?;
        let service = e.instantiate_package_service(package, name)?;
        assert_ne!(service, 0);
        assert!(matches!(
            e.call_static_java(PROBE_SERVICE, "constructed", "()I", &[])?,
            NativeReturn::Int(1)
        ));
        let result = e.call_static_java(
            "org/droidvm/lifecycle/ProbeFactory",
            "receivedServiceName",
            "(Ljava/lang/String;)Z",
            &[droidvm_emu::NativeArgument::Reference(name)],
        )?;
        assert!(
            matches!(result,NativeReturn::Boolean(value) if value==overridden),
            "{result:?}"
        );
        assert!(e.instantiate_package_service(package, service).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn handler_dispatch_routes_callbacks_before_handle_message_and_respects_uptime() -> Result<()> {
    use std::time::Duration;
    const PROBE: &str = "org/droidvm/lifecycle/ProbeHandler";
    let (mut e, _) = attached("lifecycle.apk")?;
    let clock =
        |e: &mut Engine, ms| e.configure_clock(Duration::from_secs(123), Duration::from_millis(ms));
    clock(&mut e, 42)?;
    e.configure_perfetto_sdk_tracing_v2(false)?;
    e.configure_message_queue_tail_tracking(true)?;
    let result = e.call_static_java(PROBE, "postForDispatch", "()Z", &[])?;
    assert!(matches!(result, NativeReturn::Boolean(true)), "{result:?}");
    for (ms, expected) in [
        (42, &[1, 12][..]),
        (43, &[123][..]),
        (44, &[1234, 12_341][..]),
    ] {
        clock(&mut e, ms)?;
        for &value in expected {
            assert!(e.dispatch_one_due_message()?);
            let result = e.call_static_java(PROBE, "trace", "()I", &[])?;
            assert!(
                matches!(result,NativeReturn::Int(v) if v==value),
                "{result:?}"
            );
        }
        assert!(!e.dispatch_one_due_message()?);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn thread_start_queues_one_worker_and_restores_the_parent_after_exit() -> Result<()> {
    const PROBE: &str = "org/droidvm/lifecycle/ProbeThread";
    let (mut e, _) = attached("lifecycle.apk")?;
    assert_eq!(e.pending_java_threads(), 0);
    let start = e.call_static_java(PROBE, "startWorker", "()I", &[])?;
    assert!(matches!(start, NativeReturn::Int(0)), "{start:?}");
    assert_eq!(e.pending_java_threads(), 1);
    assert_eq!(e.run_pending_java_threads(0)?, 0);
    assert_eq!(e.pending_java_threads(), 1);
    assert_eq!(e.run_pending_java_threads(1)?, 1);
    assert_eq!(e.pending_java_threads(), 0);
    let exit = e.call_static_java(PROBE, "checkExit", "()I", &[])?;
    assert!(matches!(exit, NativeReturn::Int(0)), "{exit:?}");
    assert_eq!(e.run_pending_java_threads(1)?, 0);
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn lifecycle_apk_profile_and_compiled_xml_match_their_inputs() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let apk = root.join("target/apks/lifecycle.apk");
    let device = root.join("device/device.json");
    let meta = droidvm_apk::Apk::open(&apk)?.meta;
    let profile = droidvm_apk::profile::generate(&meta, &device)?;
    assert_eq!(profile["package"], PACKAGE);
    assert_eq!(profile["versionCode"], 1);
    assert_eq!(profile["versionName"], "1.0");
    assert_eq!(profile["verified"], false);
    for (key, file) in [("apk_sha256", &apk), ("device_sha256", &device)] {
        assert_eq!(
            profile[key],
            format!("{:x}", Sha256::digest(fs::read(file)?))
        );
    }

    let mut zip = droidvm_apk::open_unique(fs::File::open(apk)?)?;
    let table = droidvm_apk::resources::directory(&mut zip)?;
    let paths = 0x7f02_0000;
    let entry = table.entry(paths).ok_or("missing xml/paths")?;
    assert_eq!((entry.type_name, entry.key), ("xml", "paths"));
    assert_eq!(entry.changing_configurations(), 0);
    let elements = table.read_xml(&mut zip, paths, 420, 36, None)?;
    assert_eq!(elements.len(), 2);
    assert_eq!((elements[0].depth, elements[0].name.as_str()), (0, "paths"));
    let child = &elements[1];
    assert_eq!((child.depth, child.name.as_str()), (1, "cache-path"));
    for (name, value) in [("name", "reports"), ("path", "reports/")] {
        assert!(child
            .attributes
            .iter()
            .any(|a| a.name == name && a.text.as_deref() == Some(value)));
    }
    assert!(table
        .read_xml(&mut zip, 0x7f01_0000, 420, 36, None)
        .is_err());
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn detached_package_selects_its_loader_only_once_and_keeps_application_unattached() -> Result<()> {
    for (filename, custom) in [("lifecycle.apk", false), ("factory.apk", true)] {
        let mut e = engine(filename)?;
        let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, None, DATA)?;
        e.bind_apk_class_loader(loader, dex)?;
        let first = e.instantiate_manifest_factory()?;
        assert_ne!(first, 0);
        let second = e.instantiate_manifest_factory()?;
        assert_ne!(second, 0);
        assert_eq!(first != second, custom);
        let pkg = e.new_detached_primary_package(loader)?;
        let app = e.instantiate_package_application(pkg)?;
        assert_ne!(app, 0);
        assert_sequence(&mut e, 12)?;
        let calls =
            e.call_static_java("org/droidvm/lifecycle/ProbeFactory", "calls", "()I", &[])?;
        assert!(matches!(calls, NativeReturn::Int(n) if n == i32::from(custom)));
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn service_state_statsd_enqueues_or_records_loss_before_battery_stats() -> Result<()> {
    use droidvm_emu::{
        service_start::{ProcessMemory, ServiceStateWrite, StartOp},
        Error,
    };
    use std::time::Duration;
    for depth in [0, 4799, 4800, 4801] {
        let (mut e, app) = service_fixture()?;
        e.configure_guest_user_unlocking_or_unlocked(true)?;
        e.configure_clock(Duration::from_secs(123), Duration::from_nanos(42_000_023))?;
        let mut policy = start_policy(StartOp::Default);
        policy.process_memory = Some(ProcessMemory::Unset {});
        policy.start_operation = Some(app_ops_policy());
        policy.statsd_queue_depth = Some(depth);
        e.configure_local_service_start(policy)?;
        let result = start_probe(&mut e, app);
        let pending = e.pending_service_start().unwrap();
        assert!(pending.stats.as_ref().unwrap().started.is_some());
        assert_eq!(pending.item.delivery_count, 0);
        assert!(pending.battery_start.is_none());
        if depth > 4800 {
            assert!(matches!(result, Err(Error::DeviceProfile(_))));
            assert!(pending.statsd.is_none());
            continue;
        }
        assert!(
            matches!(&result,Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("BatteryStatsService.noteServiceStartRunning")),
            "{result:?}"
        );
        match pending.statsd.as_ref().unwrap() {
            ServiceStateWrite::Queued {
                atom_id,
                payload,
                depth_after,
            } => {
                assert_eq!(*atom_id, 99);
                assert!(depth < 4800);
                assert_eq!(*depth_after, depth + 1);
                assert_eq!(&payload[3..11], &42_000_023u64.to_le_bytes());
                assert_eq!(&payload[16..24], &[16, 16, 39, 0, 0, 1, 5, 1]);
                let mut tail = &payload[24..];
                for name in [PACKAGE, pending.service.as_str()] {
                    assert_eq!(tail[0], 2);
                    assert_eq!(&tail[1..5], &(name.len() as u32).to_le_bytes());
                    tail = tail[5..].strip_prefix(name.as_bytes()).unwrap();
                }
                assert_eq!(tail, &[0, 1, 0, 0, 0]);
            }
            ServiceStateWrite::Dropped {
                atom_id,
                error,
                elapsed_realtime_ns,
            } => {
                assert_eq!(depth, 4800);
                assert_eq!(
                    (*atom_id, *error, *elapsed_realtime_ns),
                    (99, 1, 42_000_023)
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn battery_start_is_posted_to_the_system_handler_even_when_statsd_is_full() -> Result<()> {
    use droidvm_emu::service_start::BatteryTimeBase;
    use droidvm_emu::service_start::{BatteryStatsHandler, ProcessMemory, StartOp};
    use std::time::Duration;
    for depth in [0, 4800] {
        let (mut e, app) = service_fixture()?;
        creation_inputs(&mut e)?;
        let mut policy = start_policy(StartOp::Default);
        policy.process_memory = Some(ProcessMemory::Unset {});
        policy.start_operation = Some(app_ops_policy());
        policy.statsd_queue_depth = Some(depth);
        policy.battery_stats_handler = Some(BatteryStatsHandler::Idle {});
        e.configure_local_service_start(policy)?;
        let result = start_probe(&mut e, app);
        assert!(
            matches!(&result, Err(droidvm_emu::Error::DeviceProfile(msg)) if msg.contains("activity manager trace state")),
            "{result:?}"
        );
        let pending = e.pending_service_start().unwrap();
        let work = pending.battery_start.as_ref().unwrap();
        assert_eq!(work.uid, 10000);
        assert_eq!(work.package, PACKAGE);
        assert_eq!(work.service, format!("{PACKAGE}.ProbeService"));
        assert_eq!(
            (work.elapsed_realtime_ms, work.uptime_ms, work.when_ms),
            (42, 42, 42)
        );
        assert_eq!(pending.item.delivery_count, 0);

        assert!(e.running_battery_service().is_none());
        e.configure_clock(Duration::from_secs(456), Duration::from_millis(123))?;
        let base = BatteryTimeBase {
            past_uptime_us: 3_750,
            running_since_uptime_us: if depth == 0 { Some(10_250) } else { None },
        };
        assert!(e
            .dispatch_battery_service_start(BatteryTimeBase {
                past_uptime_us: -1,
                ..base
            })
            .is_err());
        assert!(e.pending_service_start().unwrap().battery_start.is_some());
        assert!(e.dispatch_battery_service_start(base)?);
        assert!(!e.dispatch_battery_service_start(base)?);
        let running = e.running_battery_service().unwrap();
        assert_eq!(running.source.uid, 10000);
        assert_eq!(running.source.uptime_ms, 42);
        assert_eq!(running.starts, 1);
        assert_eq!(running.running_since_ms, if depth == 0 { 35 } else { 3 });
        let pending = e.pending_service_start().unwrap();
        assert!(pending.battery_start.is_none());
        assert_eq!(pending.item.delivery_count, 0);
        assert_eq!(e.take_due_looper_message()?, None);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn bring_up_checks_trace_then_started_user_before_notifying_package_manager() -> Result<()> {
    use droidvm_emu::service_start::{BatteryStatsHandler, ProcessMemory, StartOp};
    for (trace, started, expected) in [
        (true, Some(true), "activity manager tracing"),
        (false, None, "missing service started-user state"),
        (false, Some(false), "bringDownServiceLocked"),
        (
            false,
            Some(true),
            "PackageManagerInternal.notifyComponentUsed",
        ),
    ] {
        let (mut e, app) = service_fixture()?;
        creation_inputs(&mut e)?;
        e.configure_activity_manager_trace_enabled(trace)?;
        let mut policy = start_policy(StartOp::Default);
        policy.process_memory = Some(ProcessMemory::Unset {});
        policy.start_operation = Some(app_ops_policy());
        policy.statsd_queue_depth = Some(0);
        policy.battery_stats_handler = Some(BatteryStatsHandler::Idle {});
        policy.user_started = started;
        e.configure_local_service_start(policy)?;
        let err = start_probe(&mut e, app).unwrap_err();
        assert!(err.to_string().contains(expected), "{err:?}");
        let pending = e.pending_service_start().unwrap();
        let state = pending.bring_up.as_ref().unwrap();
        assert!(!state.was_stopped && !state.first_launch);
        assert_eq!(state.start_elapsed_ns, (!trace).then_some(42_000_000));
        assert!(pending.host.is_none());
        assert_eq!(pending.item.delivery_count, 0);
        assert_eq!(e.take_due_looper_message()?, None);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn first_service_execution_accounts_before_scheduling_its_timeout() -> Result<()> {
    for (killed, native, idle, expected) in [
        (true, false, true, "killed service process"),
        (false, true, true, "native AnrTimer"),
        (false, false, false, "non-idle activity manager"),
        (false, false, true, "updateLruProcessLocked"),
    ] {
        let (mut e, app) = service_fixture()?;
        creation_inputs(&mut e)?;
        e.configure_activity_manager_trace_enabled(false)?;
        let mut policy = execution_policy();
        let input = policy.service_execution.as_mut().unwrap();
        input.host_killed = killed;
        input.anr_timer_service = native;
        input.activity_handler_idle = idle;
        e.configure_local_service_start(policy)?;
        let err = start_probe(&mut e, app).unwrap_err();
        assert!(err.to_string().contains(expected), "{err:?}");
        let pending = e.pending_service_start().unwrap();
        assert_eq!(pending.item.delivery_count, 0);
        if killed {
            assert!(pending.host.is_none() && pending.execution.is_none());
            continue;
        }
        assert_eq!(pending.host.as_ref(), Some(&pending.item.caller));
        let exec = pending.execution.as_ref().unwrap();
        assert_eq!(exec.process_state_on_request, 2);
        assert_eq!(
            (exec.restart_uptime_ms, pending.last_activity_uptime_ms),
            (42, 42)
        );
        assert_eq!(exec.executing.count, 1);
        assert_eq!(exec.executing.since_uptime_ms, 42);
        assert_eq!(exec.executing.memory_factor, 0);
        assert!(exec.execute_fg);
        if native || !idle {
            assert!(exec.timeout.is_none() && exec.executing_start_ms.is_none());
            assert_eq!(exec.execute_nesting, 0);
        } else {
            let timer = exec.timeout.as_ref().unwrap();
            assert_eq!((timer.what, timer.when_ms), (12, 20_042));
            assert_eq!(exec.executing_start_ms, Some(42));
            assert_eq!(exec.execute_nesting, 1);
        }
        assert_eq!(e.take_due_looper_message()?, None);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn component_use_posts_to_package_handler_before_process_readiness() -> Result<()> {
    use droidvm_emu::service_start::{BatteryStatsHandler, ComponentUse, ProcessMemory, StartOp};
    for (quarantined, stopped, idle, waiting, expected) in [
        (true, false, true, None, "quarantined package"),
        (false, true, true, None, "package unstop"),
        (false, false, false, None, "non-idle package"),
        (false, false, true, None, "missing pending finish attach"),
        (false, false, true, Some(true), "tempAllowlistUidLocked"),
        (false, false, true, Some(false), "realStartServiceLocked"),
    ] {
        let (mut e, app) = service_fixture()?;
        creation_inputs(&mut e)?;
        e.configure_activity_manager_trace_enabled(false)?;
        let mut policy = start_policy(StartOp::Allowed);
        policy.process_memory = Some(ProcessMemory::Unset {});
        policy.start_operation = Some(app_ops_policy());
        policy.statsd_queue_depth = Some(0);
        policy.battery_stats_handler = Some(BatteryStatsHandler::Idle {});
        policy.user_started = Some(true);
        policy.component_use = Some(ComponentUse {
            quarantined,
            stopped,
            package_handler_idle: idle,
        });
        policy.pending_finish_attach = waiting;
        e.configure_local_service_start(policy)?;
        let err = start_probe(&mut e, app).unwrap_err();
        assert!(err.to_string().contains(expected), "{err:?}");
        let pending = e.pending_service_start().unwrap();
        let state = pending.bring_up.as_ref().unwrap();
        if quarantined || stopped || !idle {
            assert!(state.hibernation_check.is_none() && state.candidate.is_none());
        } else {
            let check = state.hibernation_check.as_ref().unwrap();
            assert_eq!(
                (check.package.as_str(), check.user_id, check.when_ms),
                (PACKAGE, 0, 42)
            );
            assert_eq!(state.candidate.as_ref(), Some(&pending.item.caller));
        }
        assert!(pending.host.is_none());
        assert_eq!(pending.item.delivery_count, 0);
        assert_eq!(e.take_due_looper_message()?, None);
    }
    Ok(())
}

fn execution_policy() -> droidvm_emu::service_start::StartPolicy {
    use droidvm_emu::service_start::{
        BatteryStatsHandler, ComponentUse, ExecutionPolicy, ProcessMemory, StartOp,
    };
    let mut policy = start_policy(StartOp::Allowed);
    policy.process_memory = Some(ProcessMemory::Unset {});
    policy.start_operation = Some(app_ops_policy());
    policy.statsd_queue_depth = Some(0);
    policy.battery_stats_handler = Some(BatteryStatsHandler::Idle {});
    policy.user_started = Some(true);
    policy.component_use = Some(ComponentUse {
        quarantined: false,
        stopped: false,
        package_handler_idle: true,
    });
    policy.pending_finish_attach = Some(false);
    policy.service_execution = Some(ExecutionPolicy {
        host_killed: false,
        anr_timer_service: false,
        activity_handler_idle: true,
        lru: None,
    });
    policy
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn service_lru_distinguishes_activity_top_other_and_partition_changes() -> Result<()> {
    use droidvm_emu::service_start::ServiceLru;
    for (has_activity, service_start, activity_start) in [
        (true, 0, 0),
        (false, 1, 1),
        (false, 0, 0),
        (false, 0, 1),
        (false, 1, 0),
        (false, 1, 2),
    ] {
        let (mut e, app) = service_fixture()?;
        creation_inputs(&mut e)?;
        e.configure_activity_manager_trace_enabled(false)?;
        let mut policy = execution_policy();
        let snapshot = ServiceLru {
            has_activity,
            service_start,
            activity_start,
            sequence: i32::MAX,
            process_sequence: 9,
            last_activity_uptime_ms: 11,
        };
        policy.service_execution.as_mut().unwrap().lru = Some(snapshot);
        e.configure_local_service_start(policy)?;
        let err = start_probe(&mut e, app).unwrap_err();
        let pending = e.pending_service_start().unwrap();
        let exec = pending.execution.as_ref().unwrap();
        assert_eq!(exec.execute_nesting, 1);
        assert_eq!(pending.item.delivery_count, 0);
        if service_start > activity_start || activity_start > 1 {
            assert!(matches!(err, droidvm_emu::Error::DeviceProfile(_)));
            assert!(exec.lru.is_none());
            continue;
        }
        assert!(
            err.to_string().contains("updateServiceForegroundLocked"),
            "{err:?}"
        );
        let updated = exec.lru.unwrap();
        if has_activity {
            assert_eq!(updated, snapshot);
        } else {
            assert_eq!(updated.sequence, i32::MIN);
            assert_eq!(updated.last_activity_uptime_ms, 42);
            assert_eq!((updated.service_start, updated.activity_start), (1, 1));
            assert_eq!(
                updated.process_sequence,
                if service_start == 1 { 9 } else { i32::MIN }
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn reflected_private_fields_share_dex_storage() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let result = e.call_instance_java(CLASS, "reflectedPrivateFields", "()I", app, &[])?;
    assert!(matches!(result, NativeReturn::Int(42)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn package_info_uses_installed_manifest_and_throws_for_unknown_names() -> Result<()> {
    let (mut e, app) = attached("package.apk")?;
    let result = e.call_static_java(
        "org/droidvm/lifecycle/ProbePackage",
        "query",
        "(Landroid/content/Context;)I",
        &[droidvm_emu::NativeArgument::Reference(app)],
    )?;
    assert!(matches!(result, NativeReturn::Int(918)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_formats_dates_with_both_default_and_named_zones() -> Result<()> {
    let mut e = engine("startup.apk")?;
    e.configure_guest_named_timezone("Asia/Shanghai")?;
    e.configure_java_format_locale("US")?;
    let result = e.call_static_java("org/droidvm/lifecycle/StartupProbe", "dates", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_uses_guest_security_providers() -> Result<()> {
    let mut e = engine("startup.apk")?;
    e.configure_android_key_store(&["probe"], &[])?;
    let result = e.call_static_java(
        "org/droidvm/lifecycle/StartupProbe",
        "algorithms",
        "()I",
        &[],
    )?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn host_static_write_is_visible_to_dex_without_a_setter() -> Result<()> {
    let mut e = engine("package.apk")?;
    let name = "org/droidvm/lifecycle/ProbePackage";
    let value = droidvm_emu::NativeArgument::Int(42);
    assert!(e.set_static_field(name, "mode", "I", value).is_err());
    assert!(matches!(
        e.call_static_java(name, "readMode", "()I", &[])?,
        NativeReturn::Int(0)
    ));
    e.set_static_field(name, "mode", "I", value)?;
    assert!(matches!(
        e.call_static_java(name, "readMode", "()I", &[])?,
        NativeReturn::Int(42)
    ));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_running_processes_use_only_explicit_observations() -> Result<()> {
    use droidvm_emu::{Error, NativeArgument, RunningAppProcess};
    let (mut e, app) = attached("lifecycle.apk")?;
    configure_ipc_cache(&mut e)?;
    e.bind_activity_service(0)?;
    let read = |e: &mut Engine, missing| {
        e.call_instance_java(
            CLASS,
            "observedProcesses",
            "(Z)I",
            app,
            &[NativeArgument::Boolean(missing)],
        )
    };
    let err = read(&mut e, false).unwrap_err();
    assert!(
        matches!(&err,Error::DeviceProfile(msg) if msg.contains("missing guest running app processes")),
        "{err:?}"
    );
    let row = RunningAppProcess {
        process_name: PACKAGE.into(),
        pid: 42,
        uid: 10000,
        importance: 100,
    };
    let worker = RunningAppProcess {
        process_name: format!("{PACKAGE}:worker"),
        pid: 43,
        importance: 300,
        ..row.clone()
    };
    e.configure_running_app_processes(vec![row.clone(), worker])?;
    assert!(e
        .configure_running_app_processes(vec![row.clone(), row])
        .is_err());
    for _ in 0..2 {
        assert_eq!(read(&mut e, false)?, NativeReturn::Int(2));
    }
    let err = read(&mut e, true).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidJavaField(msg) if msg.contains("RunningAppProcessInfo;->importanceReasonCode:I")),
        "{err:?}"
    );
    e.configure_running_app_processes(vec![])?;
    assert_eq!(read(&mut e, false)?, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn reflected_context_fields_obey_the_android_member_list() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    assert_eq!(
        e.call_instance_java(CLASS, "reflectedContextFields", "()I", app, &[])?,
        NativeReturn::Int(0)
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn intent_extras_share_values_but_copy_the_bundle_map() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    assert_eq!(
        e.call_static_java(CLASS, "intentExtras", "()I", &[])?,
        NativeReturn::Int(0)
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn context_loader_matches_bound_apk_before_and_after_attachment() -> Result<()> {
    let mut e = engine("lifecycle.apk")?;
    e.prepare_main_looper()?;
    let at = e.new_detached_activity_thread()?;
    e.attach_activity_thread(at)?;
    let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, None, DATA)?;
    e.bind_apk_class_loader(loader, dex)?;
    let pkg = e.bind_primary_application(at, loader)?;
    let base = e.new_detached_context(at, pkg, 0)?;
    e.configure_build_debuggable(false)?;
    e.initialize_default_instrumentation(at, pkg, base)?;
    let app = e.instantiate_package_application(pkg)?;
    let check = |e: &mut Engine, context| {
        e.call_static_java(
            CLASS,
            "contextLoader",
            "(Landroid/content/Context;)Ljava/lang/ClassLoader;",
            &[droidvm_emu::NativeArgument::Reference(context)],
        )
    };
    assert_eq!(check(&mut e, base)?, NativeReturn::Reference(loader));
    e.attach_application_context(app, base)?;
    assert_eq!(check(&mut e, app)?, NativeReturn::Reference(loader));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn explicit_handler_callbacks_work_for_direct_and_super_calls() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(
        "org/droidvm/lifecycle/ProbeHandler",
        "explicitCallbacks",
        "()I",
        &[],
    )?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn handler_dispatch_orders_runnable_callback_and_virtual_fallback() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(
        "org/droidvm/lifecycle/ProbeHandler",
        "callbacks",
        "()I",
        &[],
    )?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn message_factories_preserve_payload_and_runnable_dispatch() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    assert_eq!(
        e.call_static_java(
            "org/droidvm/lifecycle/ProbeHandler",
            "factories",
            "()I",
            &[]
        )?,
        NativeReturn::Int(0)
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn explicit_class_lookup_honors_initialization_and_loader_identity() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    assert_eq!(
        e.call_static_java(
            CLASS,
            "explicitClassLookup",
            "(Landroid/content/Context;)I",
            &[droidvm_emu::NativeArgument::Reference(app)]
        )?,
        NativeReturn::Int(0)
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn uncaught_startup_exception_keeps_pending_identity_and_trace() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.set_static_field(
        CLASS,
        "failOnCreate",
        "Z",
        droidvm_emu::NativeArgument::Boolean(true),
    )?;
    let err = e.call_application_on_create(app).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("java/lang/IllegalStateException: startup probe"),
        "{text}"
    );
    assert!(
        text.contains("failStartup") && text.contains("onCreate"),
        "{text}"
    );
    let object = err.uncaught_java_object().unwrap();
    assert!(text.contains(&format!("0x{object:x}")));
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/IllegalStateException")
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn context_text_uses_binary_name_and_virtual_hash() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    let NativeReturn::Reference(text) =
        e.call_instance_java(CLASS, "contextText", "()Ljava/lang/String;", app, &[])?
    else {
        panic!()
    };
    let NativeReturn::Int(hash) = e.call_instance_java(CLASS, "contextHash", "()I", app, &[])?
    else {
        panic!()
    };
    let expected = format!("android.app.ContextImpl@{hash:x}");
    assert_eq!(
        e.intern_string_object(text)?,
        e.intern_utf16_string(&expected.encode_utf16().collect::<Vec<_>>())?
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_object_methods_respect_inherited_overrides_and_identity() -> Result<()> {
    use droidvm_emu::NativeArgument::{Int, Reference};
    let (mut e, app) = attached("lifecycle.apk")?;
    for kind in 0..=3 {
        let id = if kind == 3 {
            app
        } else {
            let NativeReturn::Reference(id) =
                e.call_static_java(CLASS, "sampleObject", "(I)Ljava/lang/Object;", &[Int(kind)])?
            else {
                panic!()
            };
            id
        };
        let args = [Reference(id)];
        let hash = match kind {
            1 | 2 => -42,
            _ => e.managed_identity_hash(id)? as i32,
        };
        let result = e.call_static_java(CLASS, "objectHash", "(Ljava/lang/Object;)I", &args)?;
        assert!(
            matches!(result,NativeReturn::Int(n) if n==hash),
            "{result:?}"
        );
        let expected = match kind {
            0 => format!("java.lang.Object@{hash:x}"),
            1 => "org.droidvm.lifecycle.ProbeApp$Hashed@ffffffd6".into(),
            2 => "named".into(),
            _ => format!("org.droidvm.lifecycle.ProbeApp@{hash:x}"),
        };
        for method in ["objectText", "objectValue"] {
            let NativeReturn::Reference(text) = e.call_static_java(
                CLASS,
                method,
                "(Ljava/lang/Object;)Ljava/lang/String;",
                &args,
            )?
            else {
                panic!()
            };
            assert_eq!(
                e.intern_string_object(text)?,
                e.intern_utf16_string(&expected.encode_utf16().collect::<Vec<_>>())?,
                "{method} {kind}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_object_hash_dispatches_to_string_contents() -> Result<()> {
    use droidvm_emu::NativeArgument::Reference;
    let (mut e, _) = attached("lifecycle.apk")?;
    for (units, expected) in [
        (&[97, 98, 99][..], 96354),
        (&[][..], 0),
        (&[0xd800, 0, 0xdc00][..], 53_195_776),
    ] {
        let a = e.new_utf16_string(units)?;
        let b = e.new_utf16_string(units)?;
        for id in [a, b, a] {
            let result = e.call_static_java(
                CLASS,
                "objectHash",
                "(Ljava/lang/Object;)I",
                &[Reference(id)],
            )?;
            assert!(
                matches!(result, NativeReturn::Int(n) if n == expected),
                "{result:?}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn unsupported_object_hash_reports_receiver_type_and_call_site() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let id = e.new_byte_array(&[1, 2])?;
    let err = e
        .call_static_java(
            CLASS,
            "objectHash",
            "(Ljava/lang/Object;)I",
            &[droidvm_emu::NativeArgument::Reference(id)],
        )
        .unwrap_err();
    let message = err.to_string();
    for part in [
        "Ljava/lang/Object;->hashCode()I",
        "ProbeApp->objectHash(Ljava/lang/Object;)I code unit 0",
        &format!("receiver={id:#x}, type=[B"),
    ] {
        assert!(message.contains(part), "{message}");
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_system_arraycopy_overlap_and_catchable_failures() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "copyArrays", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_class_mirror_keys_use_the_same_hash_as_object_hash_code() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "mirrorKeys", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    let class = e.intern_class(CLASS)?;
    let hash = e.class_identity_hash(class)? as i32;
    let result = e.call_static_java(
        CLASS,
        "objectHash",
        "(Ljava/lang/Object;)I",
        &[droidvm_emu::NativeArgument::Reference(class)],
    )?;
    assert!(
        matches!(result, NativeReturn::Int(value) if value == hash),
        "{result:?}"
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_builder_edits_preserve_identity_and_throw_catchable_exceptions() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "builderEdits", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_class_annotation_queries_read_visibility_inheritance_and_boolean_defaults() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "annotationQueries", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn dex_application_constructor_stores_a_new_linked_list_in_a_queue_field() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "linkedQueue", "()I", &[])?;
    assert!(matches!(result, NativeReturn::Int(0)), "{result:?}");
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn inherited_context_wrapper_dispatch_respects_application_overrides() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "inheritedBaseContext", "()I", &[])?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn file_reader_opens_guest_files_reads_utf16_and_closes() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    e.mount_read_only(
        b"/guest",
        [(b"text".to_vec(), std::sync::Arc::from("😀文\n".as_bytes()))],
    )?;
    let result = e.call_static_java(CLASS, "fileReaders", "()I", &[])?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn guest_reads_pid_cmdline_as_bytes_and_observes_explicit_absence() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    e.configure_guest_proc_file(b"/proc/1/cmdline", b"A\0\xffB\0")?;
    e.declare_absent_paths([b"/proc/27/cmdline".to_vec()])?;
    let result = e.call_static_java(CLASS, "processCommandLine", "()I", &[])?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn string_operations_follow_utf16_and_char_sequence_dispatch() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "stringOperations", "()I", &[])?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh first"]
fn string_buffer_arguments_track_mutations_across_cached_text() -> Result<()> {
    let (mut e, _) = attached("lifecycle.apk")?;
    let result = e.call_static_java(CLASS, "stringBufferArguments", "()I", &[])?;
    assert_eq!(result, NativeReturn::Int(0));
    Ok(())
}
