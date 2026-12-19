use super::{attached, engine, fs, Engine, NativeReturn, Path, Result, APK, CLASS, DATA};
use droidvm_emu::NativeArgument::{Int, Reference};

const LABEL: u32 = 0x7f01_0000;
const SETTINGS: i32 = 0x7f02_0001;

fn cookie(e: &mut Engine, value: Option<u64>, expected: i32) -> Result<()> {
    let result = e.call_static_java(
        CLASS,
        "resourceCookie",
        "(Landroid/util/TypedValue;I)I",
        &[Reference(value.ok_or("missing label")?), Int(LABEL as i32)],
    )?;
    assert!(
        matches!(result,NativeReturn::Int(n) if n == expected),
        "{result:?}"
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and tests/apks/check-sdk36.sh first"]
fn resource_cookies_follow_asset_order_and_borrowed_assets_survive_manager_close() -> Result<()> {
    let mut e = engine("lifecycle.apk")?;
    e.prepare_main_looper()?;
    let at = e.new_detached_activity_thread()?;
    e.attach_activity_thread(at)?;
    let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, None, DATA)?;
    e.bind_apk_class_loader(loader, dex)?;
    let pkg = e.bind_primary_application(at, loader)?;
    let context = e.new_detached_context(at, pkg, 0)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let first = e.primary_resource_value(loader, LABEL, 420)?;
    cookie(&mut e, first, 1)?;
    assert!(e
        .framework_and_primary_resource_value(loader, LABEL, 420)
        .is_err());
    e.install_framework_resources(
        loader,
        &fs::read(root.join("target/android36-public-resources.arsc"))?,
    )?;
    let both = e.framework_and_primary_resource_value(loader, LABEL, 420)?;
    cookie(&mut e, both, 2)?;
    let system = e.open_framework_asset(loader)?;
    let app = e.open_primary_asset(loader)?;
    let count = e.asset_string_count(app)?;
    assert!(count > 0);
    let builder = e.new_asset_builder(true)?;
    e.add_builder_asset(builder, app)?;
    let manager = e.build_static_asset_manager(builder, system)?;
    let value = e.manager_resource_value(manager, LABEL, 420)?;
    cookie(&mut e, value, 2)?;
    let detached = e.new_detached_resources(loader, false)?;
    let implementation = e.new_static_resources_impl(manager, "en-US", false)?;
    let wrapper = e.static_package_resources(pkg, implementation, true)?;
    assert_ne!(wrapper, detached);
    assert!(e
        .bind_static_context_resources(context, true, None)
        .is_err());
    assert_eq!(
        e.bind_static_context_resources(context, true, Some(false))?,
        wrapper
    );
    assert!(e
        .bind_static_context_resources(context, true, Some(false))
        .is_err());
    e.close_static_asset_manager(manager)?;
    assert!(e.manager_resource_value(manager, LABEL, 420).is_err());
    assert_eq!(e.asset_string_count(app)?, count);
    let borrowed = e.asset_resource_value(&[app], LABEL, 420)?;
    cookie(&mut e, borrowed, 1)?;
    e.close_resource_asset(app)?;
    e.close_resource_asset(app)?;
    assert!(e.asset_string_count(app).is_err());
    assert!(e.asset_resource_value(&[app], LABEL, 420).is_err());
    assert!(e.asset_string_count(system)? > 0);
    e.close_resource_asset(system)?;
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and tests/apks/check-sdk36.sh first"]
fn xml_preference_default_resolves_the_installed_label() -> Result<()> {
    let (mut e, app) = attached("lifecycle.apk")?;
    e.configure_guest_user_unlocking_or_unlocked(true)?;
    e.mount_writable(format!("{DATA}/shared_prefs").as_bytes())?;
    for _ in 0..2 {
        let result = e.call_instance_java(
            CLASS,
            "preferenceLabel",
            "(I)Ljava/lang/String;",
            app,
            &[Int(SETTINGS)],
        )?;
        let NativeReturn::Reference(value) = result else {
            panic!("expected preference text")
        };
        assert_eq!(
            e.intern_string_object(value)?,
            e.intern_utf16_string(&"DroidVM lifecycle probe".encode_utf16().collect::<Vec<_>>())?
        );
        e.drain_guest_preference_writes()?;
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and tests/apks/check-sdk36.sh first"]
fn xml_lookup_recovers_after_missing_non_xml_and_non_file_resources() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let table = fs::read(root.join("android36-public-resources.arsc"))?;
    let (mut e, app, _) = super::published_with_framework("lifecycle.apk", Some(&table))?;
    for (id, expected) in [(0, 2), (-1, 2), (LABEL as i32, 3), (SETTINGS, 1)] {
        let status = e.call_instance_java(CLASS, "xmlStatus", "(I)I", app, &[Int(id)])?;
        assert!(
            matches!(status, NativeReturn::Int(n) if n == expected),
            "{id:#x}: {status:?}"
        );
    }
    Ok(())
}
