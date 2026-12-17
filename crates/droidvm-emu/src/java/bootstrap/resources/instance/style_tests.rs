use super::*;

fn setup() -> (Engine, u64, u8, u32) {
    let path = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/android36-public-resources.arsc"
        )
        .into()
    });
    let table = droidvm_apk::resources::framework(&std::fs::read(path).unwrap()).unwrap();
    let Some(droidvm_apk::resources::DefaultValue::Simple { kind, data }) =
        table.directory.entry(0x0106_0028).unwrap().default
    else {
        panic!()
    };
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_display_properties(Some(420), None).unwrap();
    let manager = e.test_framework_manager(table).unwrap();
    let implementation = e
        .new_static_resources_impl(manager, "en-US", false)
        .unwrap();
    let config = reference(
        &e,
        implementation,
        "android/content/res/ResourcesImpl",
        "mConfiguration",
        "Landroid/content/res/Configuration;",
    )
    .unwrap();
    assign(
        &mut e,
        config,
        "android/content/res/Configuration",
        "densityDpi",
        "I",
        Value::Int(420),
    )
    .unwrap();
    let loader = e.boot_class_loader().unwrap();
    let res = create(&mut e, loader, false).unwrap();
    bind(&mut e, res, implementation, 1, 0).unwrap();
    (e, res, kind, data)
}

#[test]
#[ignore = "requires the Android SDK 36 resources.arsc fixture"]
fn android_default_theme_resolves_primary_color_on_its_original_manager() {
    let (mut e, res, kind, data) = setup();
    let theme = e.new_resource_theme(res).unwrap();
    let other = e.new_resource_theme(res).unwrap();
    let out = new_default(&mut e, OWNER, "Landroid/util/TypedValue;").unwrap();
    let style = 0x0103_013f;
    let color = 0x0101_0433;
    assert!(!e
        .resolve_resource_attribute(theme, color, out, true)
        .unwrap());
    e.apply_initial_resource_style(theme, style).unwrap();
    assert!(e.apply_initial_resource_style(theme, style).is_err());
    assert!(!e
        .resolve_resource_attribute(other, color, out, true)
        .unwrap());
    let (id, _, _) = e.resource_theme_parts(theme).unwrap();
    let key = reference(
        &e,
        id,
        "android/content/res/ResourcesImpl$ThemeImpl",
        "mKey",
        "Landroid/content/res/Resources$ThemeKey;",
    )
    .unwrap();
    assert_eq!(
        weak_map::get(&e, key, "mCount", "I").unwrap(),
        Value::Int(1)
    );
    assert_eq!(
        weak_map::get(&e, key, "mHashCode", "I").unwrap(),
        Value::Int((style as i32).wrapping_mul(31).wrapping_add(1))
    );
    assert!(e
        .resolve_resource_attribute(theme, color, out, false)
        .unwrap());
    assert_eq!(
        weak_map::get(&e, out, "resourceId", "I").unwrap(),
        Value::Int(0)
    );
    assert_eq!(weak_map::get(&e, out, "type", "I").unwrap(), Value::Int(1));
    let previous = e.new_string("stale").unwrap();
    assign(
        &mut e,
        out,
        "android/util/TypedValue",
        "string",
        "Ljava/lang/CharSequence;",
        Value::Reference(previous),
    )
    .unwrap();
    assert!(e
        .resolve_resource_attribute(theme, color, out, true)
        .unwrap());
    assert!(!e.resolve_resource_attribute(theme, 0, out, true).unwrap());
    for (name, expected) in [
        ("resourceId", 0x0106_0028),
        ("type", i32::from(kind)),
        ("data", data as i32),
        ("density", 0),
        ("assetCookie", 1),
        ("changingConfigurations", 0x200),
    ] {
        assert_eq!(
            weak_map::get(&e, out, name, "I").unwrap(),
            Value::Int(expected),
            "{name}"
        );
    }
    assert_eq!(
        weak_map::get(&e, out, "string", "Ljava/lang/CharSequence;").unwrap(),
        Value::Reference(0)
    );
}
