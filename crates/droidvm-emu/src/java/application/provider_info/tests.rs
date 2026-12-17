use super::*;
use droidvm_apk::ProviderValue;

fn fixture() -> (Engine, u64, ProviderEntry) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let app = new_default(&mut e, APP, "Landroid/content/pm/ApplicationInfo;").unwrap();
    text(&mut e, app, ITEM, "packageName", "example.app").unwrap();
    text(&mut e, app, APP, "processName", "example.app").unwrap();
    let entry = ProviderEntry {
        name: ".Init".into(),
        authorities: "example.app.init;example.app.other".into(),
        enabled: true,
        exported: false,
        direct_boot_aware: true,
        read_permission: Some("example.READ".into()),
        write_permission: None,
        grant_uri_permissions: true,
        force_uri_permissions: false,
        syncable: true,
        visible_to_instant_apps: true,
        multiprocess: false,
        process: None,
        init_order: -7,
        presentation: ProviderPresentation {
            non_localized_label: Some(" literal label ".into()),
            attribution_tags: Some("a||b|".into()),
            ..Default::default()
        },
        meta_data_order: vec!["example.Start".into()],
        meta_data: [(
            "example.Start".into(),
            ProviderValue::Text("androidx.startup".into()),
        )]
        .into(),
    };
    (e, app, entry)
}
fn field<'a>(e: &'a Engine, id: u64, owner: &str, name: &str) -> &'a Value {
    e.java_instances.values[&id]
        .fields
        .iter()
        .find(|((c, k, _), _)| c == owner && k == name)
        .unwrap()
        .1
}
fn reference(e: &Engine, id: u64, owner: &str, name: &str) -> u64 {
    let Value::Reference(id) = *field(e, id, owner, name) else {
        panic!()
    };
    id
}
fn value(e: &Engine, id: u64) -> String {
    String::from_utf16(&strings::contents(e, id).unwrap()).unwrap()
}

#[test]
fn provider_defaults_run_each_superclass_and_initialize_the_parcel_creator() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = new_default(&mut e, PROVIDER, "Landroid/content/pm/ProviderInfo;").unwrap();
    for owner in [ITEM, COMPONENT, PROVIDER] {
        assert!(e.java_instances.values[&id]
            .constructed_owners
            .contains(owner));
    }
    assert_eq!(field(&e, id, ITEM, "showUserIcon"), &Value::Int(-10000));
    assert_eq!(field(&e, id, COMPONENT, "enabled"), &Value::Boolean(true));
    assert_eq!(field(&e, id, COMPONENT, "exported"), &Value::Boolean(false));
    let Value::Reference(creator) = e.java_methods.classes[PROVIDER].fields
        [&("CREATOR".into(), "Landroid/os/Parcelable$Creator;".into())]
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&creator].class,
        "android/content/pm/ProviderInfo$1"
    );
}

#[test]
fn query_flags_control_optional_data_and_each_result_retains_the_application() {
    let (mut e, app, entry) = fixture();
    let plain = e.new_provider_info(app, &entry, 0).unwrap();
    let full = e
        .new_provider_info(app, &entry, META | URI_PATTERNS)
        .unwrap();
    assert_ne!(plain, full);
    for id in [plain, full] {
        assert_eq!(reference(&e, id, COMPONENT, "applicationInfo"), app);
        assert_eq!(
            value(&e, reference(&e, id, ITEM, "name")),
            "example.app.Init"
        );
        assert_eq!(
            value(&e, reference(&e, id, ITEM, "nonLocalizedLabel")),
            " literal label "
        );
        assert_eq!(
            value(&e, reference(&e, id, COMPONENT, "processName")),
            "example.app"
        );
        assert_eq!(
            value(&e, reference(&e, id, PROVIDER, "authority")),
            "example.app.init"
        );
        assert_eq!(
            value(&e, reference(&e, id, PROVIDER, "readPermission")),
            "example.READ"
        );
        assert_eq!(reference(&e, id, PROVIDER, "writePermission"), 0);
        assert_eq!(field(&e, id, PROVIDER, "flags"), &Value::Int(0x10_0000));
        assert_eq!(field(&e, id, PROVIDER, "initOrder"), &Value::Int(-7));
        assert_eq!(
            field(&e, id, PROVIDER, "grantUriPermissions"),
            &Value::Boolean(true)
        );
        assert_eq!(
            field(&e, id, COMPONENT, "directBootAware"),
            &Value::Boolean(true)
        );
        let tags = reference(&e, id, COMPONENT, "attributionTags");
        assert_eq!(arrays::length(&e, tags).unwrap(), 3);
        for (i, expected) in ["a", "", "b"].into_iter().enumerate() {
            assert_eq!(
                value(&e, arrays::get_reference(&e, tags, i as i32).unwrap()),
                expected
            );
        }
        assert_eq!(
            arrays::length(&e, reference(&e, id, PROVIDER, "pathPermissions")).unwrap(),
            0
        );
    }
    assert_eq!(reference(&e, plain, ITEM, "metaData"), 0);
    assert_eq!(reference(&e, plain, PROVIDER, "uriPermissionPatterns"), 0);
    assert_eq!(
        arrays::length(&e, reference(&e, full, PROVIDER, "uriPermissionPatterns")).unwrap(),
        0
    );
    let bundle = reference(&e, full, ITEM, "metaData");
    assert_eq!(e.java_instances.values[&bundle].class, "android/os/Bundle");
}

#[test]
fn process_and_icon_policies_reject_ambiguous_values_and_missing_inputs() {
    let (mut e, app, mut entry) = fixture();
    assert!(e.primary_process_providers().is_err());
    assert!(e.new_provider_info(0, &entry, 0).is_err());
    assert!(e.new_provider_info(app, &entry, 1).is_err());
    entry.process = Some(":worker".into());
    entry.presentation = ProviderPresentation {
        icon: 0x0108_0001,
        round_icon: 0x0108_0002,
        ..Default::default()
    };
    assert!(e.new_provider_info(app, &entry, 0).is_err());
    e.configure_use_round_icon(true).unwrap();
    let id = e.new_provider_info(app, &entry, 0).unwrap();
    assert_eq!(
        value(&e, reference(&e, id, COMPONENT, "processName")),
        "example.app:worker"
    );
    assert_eq!(field(&e, id, ITEM, "icon"), &Value::Int(0x0108_0002));
    assert_eq!(
        arrays::length(&e, reference(&e, id, COMPONENT, "attributionTags")).unwrap(),
        0
    );
}

#[test]
fn authority_index_respects_syncability_and_exact_names() {
    let (mut e, app, mut entry) = fixture();
    let first = "example.app.init";
    let second = "example.app.other";
    for syncable in [false, true] {
        entry.syncable = syncable;
        for authority in [first, second] {
            let candidate = authority_entry(entry.clone(), authority).unwrap();
            let id = e.new_provider_info(app, &candidate, 0).unwrap();
            let retains_sync = syncable && authority == first;
            assert_eq!(
                field(&e, id, PROVIDER, "isSyncable"),
                &Value::Boolean(retains_sync)
            );
            assert_eq!(
                value(&e, reference(&e, id, PROVIDER, "authority")),
                if retains_sync {
                    first
                } else {
                    &entry.authorities
                }
            );
        }
    }
    for missing in [
        "example.app",
        "Example.app.init",
        "example.app.init;example.app.other",
        "",
    ] {
        assert!(authority_entry(entry.clone(), missing).is_none());
    }
    entry.enabled = false;
    assert!(authority_entry(entry, first).is_none());
}
