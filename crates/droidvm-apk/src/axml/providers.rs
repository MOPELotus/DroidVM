//! Android 16 ParsedProviderUtils.java:68–160,173–211,
//! ParsedMainComponentUtils.java:64–99 and ParsingPackageUtils.java:3184–3209.
mod startup;
use super::{
    component::{check_identity, Fields},
    invalid, walk, ApkError,
};
use crate::{ProviderEntry, ProviderPresentation, ProviderValue};
pub(crate) use startup::select as startup;
use std::collections::{BTreeMap, BTreeSet};

impl Fields<'_> {
    // Android 16 ParsingPackageUtils.java:3197–3217. A resource takes
    // precedence over android:value. Resolving android:value references
    // would require the guest resource configuration, so reject them here.
    fn metadata_value(&self, budget: &mut usize) -> Result<ProviderValue, ApkError> {
        if let Some(&(ty, id, _)) = self.values.get("resource") {
            if ty != 1 || id >> 24 == 0 || id & 0x00ff_0000 == 0 {
                return Err(invalid("invalid provider metadata resource ID"));
            }
            return Ok(ProviderValue::Resource(id));
        }
        match self.values.get("value") {
            Some(&(3, _, _)) => self.text("value", budget).map(ProviderValue::Text),
            Some(&(4, bits, _)) => Ok(ProviderValue::FloatBits(bits)),
            Some(&(0x12, value, _)) => Ok(ProviderValue::Boolean(value != 0)),
            Some(&(0x10..=0x1f, value, _)) => Ok(ProviderValue::Integer(value as i32)),
            _ => Err(invalid("missing or unsupported provider metadata value")),
        }
    }

    // Android 16 ParsedComponentUtils.java:46–96, ParsedMainComponentUtils.java:106–111.
    fn presentation(&self, budget: &mut usize) -> Result<ProviderPresentation, ApkError> {
        let reference = |key: &str| match self.values.get(key) {
            None | Some(&(1, 0, _)) => Ok(0),
            Some(&(1, id, _)) if id >> 24 != 0 && id & 0x00ff_0000 != 0 => Ok(id),
            _ => Err(invalid(&format!("expected resource android:{key}"))),
        };
        let (label, non_localized_label) = if matches!(self.values.get("label"), Some((3, _, _))) {
            (0, Some(self.text("label", budget)?))
        } else {
            (reference("label")?, None)
        };
        Ok(ProviderPresentation {
            label,
            non_localized_label,
            icon: reference("icon")?,
            round_icon: reference("roundIcon")?,
            logo: reference("logo")?,
            banner: reference("banner")?,
            description: reference("description")?,
            attribution_tags: self
                .values
                .contains_key("attributionTags")
                .then(|| self.text("attributionTags", budget))
                .transpose()?,
        })
    }

    fn provider(
        &self,
        target_sdk: u32,
        app_permission: Option<&str>,
        budget: &mut usize,
    ) -> Result<ProviderEntry, ApkError> {
        for key in ["singleUser", "systemUserOnly"] {
            if self.boolean(key, false)? {
                return Err(invalid(&format!("unsupported provider android:{key}")));
            }
        }
        if self.values.contains_key("splitName") {
            return Err(invalid("unsupported provider splitName"));
        }
        let init_order = match self.values.get("initOrder") {
            None => 0,
            Some(&(0x10 | 0x11, v, _)) => v as i32,
            _ => return Err(invalid("expected integer provider initOrder")),
        };
        let process = self.process(budget)?;
        let name = self.class_name(budget)?;
        let permission = self.permission("permission", app_permission, budget)?;
        Ok(ProviderEntry {
            name,
            authorities: self.text("authorities", budget)?,
            presentation: self.presentation(budget)?,
            enabled: self.boolean("enabled", true)?,
            exported: self.boolean("exported", target_sdk < 17)?,
            // Only system scans promote the application-wide flag
            // (Android 16 ScanPackageUtils.java:925–946).
            direct_boot_aware: self.boolean("directBootAware", false)?,
            read_permission: self.permission("readPermission", permission.as_deref(), budget)?,
            write_permission: self.permission("writePermission", permission.as_deref(), budget)?,
            grant_uri_permissions: self.boolean("grantUriPermissions", false)?,
            force_uri_permissions: self.boolean("forceUriPermissions", false)?,
            syncable: self.boolean("syncable", false)?,
            visible_to_instant_apps: self.boolean("visibleToInstantApps", false)?,
            multiprocess: self.boolean("multiprocess", false)?,
            process,
            init_order,
            meta_data_order: Vec::new(),
            meta_data: BTreeMap::new(),
        })
    }
}

pub(crate) fn parse(data: &[u8]) -> Result<Vec<ProviderEntry>, ApkError> {
    declarations(data, None)
}

fn declarations(data: &[u8], package: Option<&str>) -> Result<Vec<ProviderEntry>, ApkError> {
    let mut providers = Vec::new();
    let mut authorities = BTreeSet::new();
    let mut seen = false;
    let mut target_sdk = None;
    let mut app_permission = None;
    let mut app = false;
    let mut provider = false;
    let mut metadata = false;
    let mut budget = 16 * 1024 * 1024;
    walk(data, true, |depth, element, attrs| {
        if depth == 1 {
            app = element == "application";
        }
        if depth <= 2 {
            provider = depth == 2 && app && element == "provider";
        }
        if depth <= 3 {
            metadata = depth == 3 && provider && element == "meta-data";
        }
        match depth {
            0 => {
                if let Some(package) = package {
                    check_identity(&attrs, package)?;
                } else {
                    attrs.each(|_, _, _| Ok(()))?;
                }
            }
            1 if element == "uses-sdk" => {
                if seen || target_sdk.is_some() {
                    return Err(invalid("late or duplicate uses-sdk"));
                }
                target_sdk = Some(Fields::read(&attrs)?.target_sdk()?);
            }
            1 if app => {
                let fields = Fields::read(&attrs)?;
                if let Some(package) = package {
                    if fields.values.contains_key("process")
                        && fields.text("process", &mut budget)? != package
                    {
                        return Err(invalid("non-default application process"));
                    }
                }
                if seen
                    || !fields.boolean("enabled", true)?
                    || fields.boolean("cantSaveState", false)?
                {
                    return Err(invalid("duplicate, disabled or heavy-weight application"));
                }
                app_permission = fields.permission("permission", None, &mut budget)?;
                seen = true;
            }
            2 if app && element == "sdk-library" && package.is_some() => {
                return Err(invalid("unsupported SDK library startup"))
            }
            2 if provider => {
                // ParsingUtils.DEFAULT_TARGET_SDK_VERSION is 0 without uses-sdk.
                let entry = Fields::read(&attrs)?.provider(
                    target_sdk.unwrap_or(0),
                    app_permission.as_deref(),
                    &mut budget,
                )?;
                for authority in entry.authorities.split(';') {
                    if authority.is_empty()
                        || authority.contains(char::is_whitespace)
                        || !authorities.insert(authority.to_owned())
                    {
                        return Err(invalid("invalid or duplicate provider authority"));
                    }
                }
                providers.push(entry);
            }
            3 if metadata => {
                let fields = Fields::read(&attrs)?;
                let name = fields.text("name", &mut budget)?;
                let value = fields.metadata_value(&mut budget)?;
                let entry = providers
                    .last_mut()
                    .ok_or_else(|| invalid("missing provider"))?;
                budget = budget
                    .checked_sub(name.len())
                    .ok_or_else(|| invalid("provider metadata key order exceeds limit"))?;
                entry.meta_data_order.push(name.clone());
                if entry.meta_data.insert(name, value).is_some() {
                    return Err(invalid("duplicate provider meta-data key"));
                }
            }
            // A nested grant can turn grantUriPermissions on even if the
            // attribute says false. Do not discard the path restrictions.
            3 if provider && matches!(element, "grant-uri-permission" | "path-permission") => {
                return Err(invalid("unsupported provider URI or path permission"))
            }
            3 if provider && element == "intent-filter" => {
                return Err(invalid("unsupported provider intent-filter ordering"))
            }
            _ if metadata => return Err(invalid("unexpected provider meta-data child")),
            _ => attrs.each(|_, _, _| Ok(()))?,
        }
        Ok(())
    })?;
    if !seen {
        return Err(invalid("missing application"));
    }
    Ok(providers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axml::component_fixture::*;
    #[test]
    fn startup_uses_component_map_order_for_ties_and_signed_priorities() {
        let xml = manifest(|xml| {
            // JDK package + class hash codes for example.app.Aa and .BB
            // both equal 1540731854. Other is -1492979460, P is -1831603748.
            for (name, authority, priority) in [
                (32, 21, 0),
                (33, 25, 0),
                (26, 35, 0),
                (20, 36, 0),
                (22, 37, i32::MIN),
                (23, 38, i32::MAX),
            ] {
                start(
                    xml,
                    18,
                    &[
                        [15, 0, NONE, STR, name],
                        [15, 5, NONE, STR, authority],
                        [15, 6, NONE, INT, priority as u32],
                    ],
                );
                end(xml, 18);
            }
        });
        let mut zip = archive(&xml);
        let entries = crate::default_process_providers(&mut zip, "example.app").unwrap();
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            [
                "example.Value",
                "example.app.BB",
                "example.app.Aa",
                "example.app.Other",
                "example.app.P",
                "example.Key"
            ]
        );
        assert!(crate::default_process_providers(&mut zip, "example.other").is_err());
    }

    #[test]
    fn multiprocess_does_not_bypass_startup_process_or_enabled_filter() {
        let xml = manifest(|xml| {
            for (name, authority, attr) in [
                (20, 21, [15, 1, NONE, BOOL, 0]),
                (34, 25, [15, 3, NONE, STR, 30]), // duplicate disabled .P
                (26, 35, [15, 3, NONE, STR, 24]), // :worker
                (42, 36, [15, 3, NONE, STR, 22]), // example.Key
                (43, 37, [15, 3, NONE, STR, 30]), // explicit main
            ] {
                start(
                    xml,
                    18,
                    &[
                        [15, 0, NONE, STR, name],
                        [15, 5, NONE, STR, authority],
                        [15, 4, NONE, BOOL, NONE],
                        attr,
                    ],
                );
                end(xml, 18);
            }
        });
        let mut zip = archive(&xml);
        let raw = crate::application_providers(&mut zip).unwrap();
        assert_eq!(raw.len(), 5);
        assert!(raw.iter().all(|p| p.multiprocess));
        assert_eq!(raw[0].name, ".P");
        let selected = crate::default_process_providers(&mut zip, "example.app").unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].name, "example.app.Z");
        assert!(selected[0].multiprocess);
    }

    #[test]
    fn startup_requires_unambiguous_package_and_default_process() {
        let pkg = [NONE, 29, NONE, STR, 30];
        for (root, app) in [
            (vec![], vec![]),
            (vec![pkg, pkg], vec![]),
            (vec![pkg, [15, 31, NONE, STR, 30]], vec![]),
            (vec![pkg], vec![[15, 3, NONE, STR, 24]]),
            (vec![pkg], vec![[15, 1, NONE, BOOL, 0]]),
        ] {
            let xml = with_headers(&root, &app, |_| {});
            assert!(crate::default_process_providers(&mut archive(&xml), "example.app").is_err());
        }
    }

    #[test]
    fn providers_preserve_manifest_order_and_own_metadata_only() {
        let bytes = manifest(|xml| {
            start(
                xml,
                18,
                &[
                    NAME,
                    AUTH,
                    [15, 1, NONE, BOOL, 0],
                    [15, 4, NONE, BOOL, NONE],
                    [15, 6, NONE, INT, (-4i32) as u32],
                    [15, 3, NONE, STR, 24],
                ],
            );
            start(xml, 19, &[KEY, VALUE]);
            end(xml, 19);
            end(xml, 18);
            start(xml, 27, &[]);
            start(xml, 19, &[KEY]);
            end(xml, 19);
            end(xml, 27);
            start(xml, 18, &[[15, 0, NONE, STR, 26], [15, 5, NONE, STR, 25]]);
            end(xml, 18);
        });
        let entries = parse(&bytes).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0],
            ProviderEntry {
                name: ".P".into(),
                authorities: "a;b".into(),
                presentation: ProviderPresentation::default(),
                enabled: false,
                exported: true,
                direct_boot_aware: false,
                read_permission: None,
                write_permission: None,
                grant_uri_permissions: false,
                force_uri_permissions: false,
                syncable: false,
                visible_to_instant_apps: false,
                multiprocess: true,
                process: Some(":worker".into()),
                init_order: -4,
                meta_data_order: vec!["example.Key".into()],
                meta_data: BTreeMap::from([(
                    "example.Key".into(),
                    ProviderValue::Text("example.Value".into())
                )])
            }
        );
        assert!(entries[1].enabled);
        assert_eq!(entries[1].init_order, 0);
        assert_eq!(entries[1].process, None);
        assert!(entries[1].meta_data.is_empty());
        assert_eq!(parse(&manifest(|_| {})).unwrap(), Vec::new());
    }

    #[test]
    fn rejects_invalid_attributes_and_unsupported_activation_rules() {
        for attrs in [
            vec![NAME],
            vec![AUTH],
            vec![NAME, AUTH, NAME],
            vec![NAME, [NONE, 5, NONE, STR, 21]],
            vec![NAME, [15, 5, 21, STR, 20]],
            vec![NAME, AUTH, [15, 6, NONE, BOOL, 1]],
            vec![NAME, AUTH, [15, 1, NONE, INT, 1]],
            vec![NAME, AUTH, [15, 4, NONE, INT, NONE]],
            vec![NAME, AUTH, [15, 9, NONE, BOOL, NONE]],
            vec![NAME, AUTH, [15, 11, NONE, STR, 25]],
            vec![NAME, AUTH, [15, 13, NONE, STR, 25]],
            vec![NAME, AUTH, [15, 3, NONE, STR, 25]],
        ] {
            assert!(
                parse(&manifest(|xml| {
                    start(xml, 18, &attrs);
                    end(xml, 18);
                }))
                .is_err(),
                "{attrs:?}"
            );
        }
        let bytes = manifest(|xml| {
            let ns = xml.len() + 4;
            start(xml, 18, &[NAME, AUTH]);
            xml[ns] = 15;
            end(xml, 18);
            let i = xml.len() - 2;
            xml[i] = 15;
        });
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn metadata_keeps_declaration_order_independent_of_lexical_order() {
        let bytes = manifest(|xml| {
            start(xml, 18, &[NAME, AUTH]);
            for name in [23, 22] {
                start(xml, 19, &[[15, 0, NONE, STR, name], VALUE]);
                end(xml, 19);
            }
            end(xml, 18);
        });
        let entries = parse(&bytes).unwrap();
        assert_eq!(entries[0].meta_data_order, ["example.Value", "example.Key"]);
    }

    #[test]
    fn metadata_preserves_types_and_resource_precedence() {
        let values = [
            ([15, 7, NONE, INT, u32::MAX], ProviderValue::Integer(-1)),
            ([15, 7, NONE, BOOL, 1], ProviderValue::Boolean(true)),
            (
                [15, 7, NONE, 0x1c00_0008, 0xff00_0000],
                ProviderValue::Integer(-16_777_216),
            ),
            (
                [15, 7, NONE, 0x0400_0008, 0x8000_0000],
                ProviderValue::FloatBits(0x8000_0000),
            ),
            (
                [15, 8, NONE, 0x0100_0008, 0x7f01_0001],
                ProviderValue::Resource(0x7f01_0001),
            ),
        ];
        for (attr, expected) in values {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                let mut attrs = vec![KEY, attr];
                if attr[1] == 8 {
                    attrs.push(VALUE);
                }
                start(xml, 19, &attrs);
                end(xml, 19);
                end(xml, 18);
            });
            assert_eq!(parse(&bytes).unwrap()[0].meta_data["example.Key"], expected);
        }
    }

    #[test]
    fn rejects_duplicate_authorities_and_unrepresentable_metadata() {
        for metadata in [
            vec![KEY],
            vec![KEY, VALUE, VALUE],
            vec![KEY, [15, 7, NONE, 0x0100_0008, 0x7f01_0000]],
            vec![KEY, [15, 8, NONE, 0x0100_0008, 1]],
        ] {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                start(xml, 19, &metadata);
                end(xml, 19);
                end(xml, 18);
            });
            assert!(parse(&bytes).is_err());
        }
        for tag in [18, 19, 28] {
            let bytes = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                if tag == 18 {
                    end(xml, 18);
                    start(xml, 18, &[[15, 0, NONE, STR, 26], AUTH]);
                } else {
                    for _ in 0..2 {
                        start(xml, tag, &[KEY, VALUE]);
                        end(xml, tag);
                    }
                }
                end(xml, 18);
            });
            assert!(parse(&bytes).is_err());
        }
    }

    fn single(
        sdk: Option<&[Attr]>,
        app: &[Attr],
        provider: &[Attr],
    ) -> Result<ProviderEntry, ApkError> {
        let xml = with_sdk(&[[NONE, 29, NONE, STR, 30]], app, sdk, |xml| {
            start(xml, 18, &[&[NAME, AUTH][..], provider].concat());
            end(xml, 18);
        });
        Ok(crate::default_process_providers(&mut archive(&xml), "example.app")?.remove(0))
    }

    #[test]
    fn component_resources_keep_literal_labels_distinct_from_references() {
        let items = [
            "label",
            "icon",
            "roundIcon",
            "banner",
            "logo",
            "description",
        ];
        let refs = items.map(|name| attr(name, 0x0100_0008, 0x7f01_0001));
        let p = single(None, &[], &refs).unwrap().presentation;
        assert_eq!(
            [
                p.label,
                p.icon,
                p.round_icon,
                p.banner,
                p.logo,
                p.description
            ],
            [0x7f01_0001; 6]
        );
        assert_eq!(p.non_localized_label, None);
        for key in items {
            assert!(single(None, &[], &[attr(key, 0x0100_0008, 0x7f00_0001)]).is_err());
        }
        let p = single(
            None,
            &[],
            &[attr("label", STR, 23), attr("attributionTags", STR, 22)],
        )
        .unwrap()
        .presentation;
        assert_eq!(p.label, 0);
        assert_eq!(p.non_localized_label.as_deref(), Some("example.Value"));
        assert_eq!(p.attribution_tags.as_deref(), Some("example.Key"));
    }

    #[test]
    fn export_defaults_follow_target_then_minimum_and_explicit_override() {
        for (api, expected) in [(16, true), (17, false), (36, false)] {
            let sdk = [
                attr("minSdkVersion", INT, 1),
                attr("targetSdkVersion", INT, api),
            ];
            assert_eq!(single(Some(&sdk), &[], &[]).unwrap().exported, expected);
            assert_eq!(
                single(Some(&[attr("minSdkVersion", INT, api)]), &[], &[])
                    .unwrap()
                    .exported,
                expected
            );
            let explicit = attr("exported", BOOL, u32::from(!expected));
            assert_ne!(
                single(Some(&sdk), &[], &[explicit]).unwrap().exported,
                expected
            );
        }
        assert!(single(None, &[], &[]).unwrap().exported);
        assert!(single(Some(&[]), &[], &[]).unwrap().exported);
    }

    #[test]
    fn permissions_inherit_independently_and_empty_clears_the_fallback() {
        let app = [
            attr("permission", STR, 22),
            attr("directBootAware", BOOL, NONE),
        ];
        let inherited = single(None, &app, &[]).unwrap();
        assert_eq!(inherited.read_permission.as_deref(), Some("example.Key"));
        assert_eq!(inherited.write_permission.as_deref(), Some("example.Key"));
        assert!(!inherited.direct_boot_aware);
        let own = single(
            None,
            &app,
            &[attr("permission", STR, 23), attr("readPermission", STR, 45)],
        )
        .unwrap();
        assert_eq!(own.read_permission, None);
        assert_eq!(own.write_permission.as_deref(), Some("example.Value"));
        let clear = single(
            None,
            &app,
            &[
                attr("permission", STR, 45),
                attr("writePermission", STR, 23),
            ],
        )
        .unwrap();
        assert_eq!(clear.read_permission, None);
        assert_eq!(clear.write_permission.as_deref(), Some("example.Value"));
    }

    #[test]
    fn provider_flags_require_exact_types_and_path_permissions_fail_closed() {
        let flags = [
            "directBootAware",
            "grantUriPermissions",
            "forceUriPermissions",
            "syncable",
            "visibleToInstantApps",
        ];
        let entry = single(None, &[], &flags.map(|k| attr(k, BOOL, NONE))).unwrap();
        assert!(
            entry.direct_boot_aware && entry.grant_uri_permissions && entry.force_uri_permissions
        );
        assert!(entry.syncable && entry.visible_to_instant_apps);
        for flag in flags {
            assert!(single(None, &[], &[attr(flag, INT, 1)]).is_err());
        }
        for key in ["permission", "readPermission", "writePermission"] {
            assert!(single(None, &[], &[attr(key, 0x0100_0008, 0x7f01_0001)]).is_err());
        }
        for sdk in [
            vec![attr("targetSdkVersion", STR, 23)],
            vec![attr("minSdkVersion", INT, 0)],
            vec![attr("targetSdkVersion", INT, 16); 2],
        ] {
            assert!(single(Some(&sdk), &[], &[]).is_err());
        }
        for child in [46, 47] {
            let xml = manifest(|xml| {
                start(xml, 18, &[NAME, AUTH]);
                start(xml, child, &[]);
                end(xml, child);
                end(xml, 18);
            });
            assert!(parse(&xml).is_err());
        }
    }
}
