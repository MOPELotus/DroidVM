use super::*;
use crate::axml::component_fixture::*;

fn text(key: &str, s: &str) -> Attr {
    attr(key, STR, word(s))
}
fn one(
    sdk: &[Attr],
    app: &[Attr],
    attrs: &[Attr],
    filtered: bool,
) -> Result<ServiceEntry, ApkError> {
    let root = [NONE, word("package"), NONE, STR, word("example.app")];
    let xml = with_sdk(&[root], app, Some(sdk), |xml| {
        start(xml, word("service"), &[&[NAME][..], attrs].concat());
        if filtered {
            start(xml, word("intent-filter"), &[]);
            end(xml, word("intent-filter"));
        }
        end(xml, word("service"));
    });
    Ok(crate::application_services(&mut archive(&xml))?.remove(0))
}

#[test]
fn export_defaults_follow_filters_and_target_including_minimum_fallback() {
    let target = |api| attr("targetSdkVersion", INT, api);
    let explicit = |value| attr("exported", BOOL, value);
    for api in [16, 30, 31, 36] {
        let entry = one(&[target(api)], &[], &[], false).unwrap();
        assert!(!entry.exported && !entry.has_intent_filters);
        assert_eq!(entry.foreground_service_type, 0);
        let filtered = one(&[target(api)], &[], &[], true);
        if api >= 31 {
            assert!(filtered.is_err());
        } else {
            let e = filtered.unwrap();
            assert!(e.exported && e.has_intent_filters);
        }
        assert!(
            !one(&[target(api)], &[], &[explicit(0)], true)
                .unwrap()
                .exported
        );
        assert!(
            one(&[target(api)], &[], &[explicit(1)], false)
                .unwrap()
                .exported
        );
    }
    assert!(one(&[attr("minSdkVersion", INT, 31)], &[], &[], true).is_err());
}

#[test]
fn package_and_application_defaults_preserve_process_and_permission_identity() {
    let app = [
        text("process", ":worker"),
        text("permission", "example.PERMISSION"),
        attr("enabled", BOOL, 0),
    ];
    let entry = one(&[], &app, &[], false).unwrap();
    assert_eq!(entry.name, "example.app.P");
    assert_eq!(entry.process, "example.app:worker");
    assert_eq!(entry.permission.as_deref(), Some("example.PERMISSION"));
    assert!(!entry.application_enabled && entry.enabled);
    for (process, expected) in [
        (":private", "example.app:private"),
        ("remote.process", "remote.process"),
        ("", "example.app:worker"),
    ] {
        let entry = one(
            &[],
            &app,
            &[text("permission", ""), text("process", process)],
            false,
        )
        .unwrap();
        assert_eq!(entry.process, expected);
        assert_eq!(entry.permission, None);
    }
    let entry = one(&[], &app, &[text("permission", "example.Key")], false).unwrap();
    assert_eq!(entry.permission.as_deref(), Some("example.Key"));
}

#[test]
fn direct_services_keep_declaration_order_without_cross_component_state() {
    let xml = manifest(|xml| {
        let service = word("service");
        let filter = word("intent-filter");
        start(xml, service, &[text("name", "Other")]);
        end(xml, service);
        start(xml, word("activity"), &[NAME]);
        start(xml, filter, &[]);
        end(xml, filter);
        start(xml, service, &[NAME]);
        end(xml, service);
        end(xml, word("activity"));
        start(
            xml,
            service,
            &[
                text("name", "de.library.Job"),
                attr("enabled", BOOL, 0),
                attr("foregroundServiceType", 0x1100_0008, 0x4000_0001),
            ],
        );
        start(xml, filter, &[]);
        end(xml, filter);
        end(xml, service);
    });
    let entries = parse(&xml).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "example.app.Other");
    assert_eq!(entries[0].process, "example.app");
    assert!(!entries[0].exported && !entries[0].has_intent_filters);
    assert_eq!(entries[1].name, "de.library.Job");
    assert!(entries[1].exported && !entries[1].enabled);
    assert_eq!(entries[1].foreground_service_type, 0x4000_0001);
}

#[test]
fn service_flags_use_compiled_android_resource_ids() {
    let keys = [
        "directBootAware",
        "stopWithTask",
        "isolatedProcess",
        "externalService",
        "useAppZygote",
        "allowSharedIsolatedProcess",
        "singleUser",
        "systemUserOnly",
        "visibleToInstantApps",
    ];
    let e = one(&[], &[], &keys.map(|key| attr(key, BOOL, u32::MAX)), false).unwrap();
    assert!(e.direct_boot_aware && e.stop_with_task && e.isolated_process);
    assert!(e.external_service && e.use_app_zygote && e.allow_shared_isolated_process);
    assert!(e.single_user && e.system_user_only && e.visible_to_instant_apps);
}

#[test]
fn invalid_or_unresolved_launch_attributes_do_not_become_defaults() {
    let mut wrong_ns = attr("stopWithTask", BOOL, 1);
    wrong_ns[0] = NONE;
    let mut mismatch = attr("foregroundServiceType", INT, 1);
    mismatch[2] = word("Other");
    for a in [
        wrong_ns,
        attr("foregroundServiceType", 0x0100_0008, 0x7f01_0001),
        text("process", "Other"),
        NAME,
        text("splitName", "Other"),
        attr("isolatedProcess", INT, 1),
        attr("featureFlag", STR, word("Other")),
    ] {
        assert!(one(&[], &[], &[a], false).is_err());
    }
    assert!(one(&[], &[], &[mismatch, mismatch], false).is_err());
    let heavy = [attr("cantSaveState", BOOL, 1)];
    assert!(one(&[], &heavy, &[], false).is_err());
    assert!(one(&[], &heavy, &[text("process", ":worker")], false).is_ok());
}

#[test]
fn service_metadata_and_labels_do_not_leak_between_siblings() {
    let xml = manifest(|xml| {
        let service = word("service");
        let meta = word("meta-data");
        start(xml, service, &[NAME, text("label", "example.Value")]);
        start(
            xml,
            meta,
            &[KEY, attr("resource", 0x0100_0008, 0x7f01_0001)],
        );
        end(xml, meta);
        start(xml, meta, &[text("name", "Other"), VALUE]);
        end(xml, meta);
        end(xml, service);
        start(xml, service, &[text("name", "Other")]);
        end(xml, service);
    });
    let entries = parse(&xml).unwrap();
    assert_eq!(
        entries[0].presentation.non_localized_label.as_deref(),
        Some("example.Value")
    );
    assert_eq!(entries[0].meta_data_order, ["example.Key", "Other"]);
    assert_eq!(
        entries[0].meta_data["example.Key"],
        crate::ComponentValue::Resource(0x7f01_0001)
    );
    assert_eq!(
        entries[0].meta_data["Other"],
        crate::ComponentValue::Text("example.Value".into())
    );
    assert!(entries[1].meta_data.is_empty());
    assert_eq!(
        entries[1].presentation,
        crate::ComponentPresentation::default()
    );
}
