//! Android 16 PackageInfoUtils.java:673–717, 885–919. Project a provider
//! from the primary APK for a fresh, unlocked install with no user overrides.
use crate::java::{
    arrays,
    bootstrap::new_default,
    constructors::{assign, throwable},
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::{ProviderEntry, ProviderPresentation};

pub(super) const ITEM: &str = "android/content/pm/PackageItemInfo";
const APP: &str = "android/content/pm/ApplicationInfo";
pub(super) const COMPONENT: &str = "android/content/pm/ComponentInfo";
const PROVIDER: &str = "android/content/pm/ProviderInfo";
pub(super) const STRING: &str = "Ljava/lang/String;";
pub(super) const META: u32 = 0x80;
const URI_PATTERNS: u32 = 0x800;

fn invalid(text: &str) -> Error {
    Error::InvalidJavaObject(text.into())
}

pub(super) fn identity(e: &Engine, info: u64) -> Result<(u64, String), Error> {
    let instance = e
        .java_instances
        .values
        .get(&info)
        .filter(|v| v.class == APP && v.construction == Construction::Complete)
        .ok_or_else(|| invalid("expected a constructed ApplicationInfo"))?;
    let Some(&Value::Reference(package)) =
        instance
            .fields
            .get(&(ITEM.into(), "packageName".into(), STRING.into()))
    else {
        return Err(invalid("missing application package"));
    };
    let name = String::from_utf16(&strings::contents(e, package)?)
        .map_err(|_| invalid("invalid package encoding"))?;
    if name.is_empty() || name.contains(['/', ';', '[', '\0']) {
        return Err(invalid("invalid application package"));
    }
    if let Some(archive) = &e.java_methods.archive {
        let declared = archive
            .package_meta
            .as_ref()
            .map_err(|s| Error::DeviceProfile(s.clone()))?;
        if declared.package != name {
            return Err(invalid("component package mismatch"));
        }
    }
    Ok((package, name))
}

fn binary_name(package: &str, entry: &ProviderEntry) -> Result<String, Error> {
    super::manifest_name(
        &format!("{}/", package.replace('.', "/")),
        Some(&entry.name),
    )
    .map(|name| name.replace('/', "."))
}

pub(super) fn put_ref(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
    value: u64,
) -> Result<(), Error> {
    assign(e, id, owner, name, ty, Value::Reference(value))
}

pub(super) fn text(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    value: &str,
) -> Result<(), Error> {
    let object = e.new_string(value)?;
    put_ref(e, id, owner, name, STRING, object)
}

// ParsedMainComponentUtils.java:106–111 uses Java String.split("\\|").
// The empty string has no matches. Otherwise trailing empty parts disappear.
fn tags(e: &mut Engine, raw: Option<&str>) -> Result<u64, Error> {
    let parts = raw.into_iter().flat_map(|s| {
        let trimmed = s.trim_end_matches('|');
        trimmed
            .split('|')
            .filter(move |_| s.is_empty() || !trimmed.is_empty())
    });
    let n =
        i32::try_from(parts.clone().count()).map_err(|_| invalid("too many attribution tags"))?;
    let array = arrays::allocate(e, PROVIDER, "[Ljava/lang/String;", n)?;
    for (i, value) in parts.enumerate() {
        let object = e.new_string(value)?;
        arrays::put_reference(e, array, i as i32, object)?;
    }
    Ok(array)
}

pub(super) fn presentation(
    e: &mut Engine,
    id: u64,
    package: &str,
    p: &ProviderPresentation,
) -> Result<(), Error> {
    for value in [
        p.icon,
        p.round_icon,
        p.logo,
        p.banner,
        p.label,
        p.description,
    ] {
        if value != 0 && value >> 24 != 1 {
            let archive = e
                .java_methods
                .archive
                .as_ref()
                .ok_or_else(|| Error::DeviceProfile("missing APK resources".into()))?;
            let (_, table) = archive.application_resources(
                package,
                e.installed_framework_table(e.active_apk_loader()?)?,
            )?;
            if table.entry(value).is_none() {
                return Err(Error::DeviceProfile("missing component resource".into()));
            }
        }
    }
    let icon = e.application_icon(p.icon, p.round_icon)?;
    for (owner, name, value) in [
        (ITEM, "icon", icon),
        (ITEM, "logo", p.logo),
        (ITEM, "banner", p.banner),
        (ITEM, "labelRes", p.label),
        (COMPONENT, "descriptionRes", p.description),
    ] {
        assign(e, id, owner, name, "I", Value::Int(value as i32))?;
    }
    if let Some(label) = &p.non_localized_label {
        let literal = e.new_string(label)?;
        put_ref(
            e,
            id,
            ITEM,
            "nonLocalizedLabel",
            "Ljava/lang/CharSequence;",
            literal,
        )?;
    }
    // ParsedMainComponentImpl.java:104–105 returns an empty array if absent.
    let values = tags(e, p.attribution_tags.as_deref())?;
    put_ref(
        e,
        id,
        COMPONENT,
        "attributionTags",
        "[Ljava/lang/String;",
        values,
    )
}

// ComponentResolver.java:298–329. Only the first authority retains
// syncability. Later keys share a copy with all names and syncability off.
fn authority_entry(mut entry: ProviderEntry, authority: &str) -> Option<ProviderEntry> {
    let index = entry
        .authorities
        .split(';')
        .position(|key| key == authority)?;
    if !entry.enabled {
        return None;
    }
    entry.syncable &= index == 0;
    Some(entry)
}

impl Engine {
    // PackageUserStateUtils.java:143–182, default component matching.
    pub(super) fn component_available(&self, direct_boot_aware: bool) -> Result<bool, Error> {
        if direct_boot_aware {
            return Ok(true);
        }
        self.java_methods
            .preferences
            .unlocked
            .ok_or_else(|| Error::DeviceProfile("missing guest user unlock state".into()))
    }

    /// Providers selected for the installed primary APK's default process,
    /// in startup order with dotted binary names. Does not instantiate them.
    pub fn primary_process_providers(&self) -> Result<Vec<ProviderEntry>, Error> {
        let package = self
            .java_methods
            .app_prefix
            .as_deref()
            .and_then(|prefix| prefix.strip_suffix('/'))
            .ok_or_else(|| Error::DeviceProfile("missing primary application prefix".into()))?
            .replace('/', ".");
        self.java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?
            .default_process_providers(&package)
    }

    // ComponentResolverBase.java:144–164 returns null for a missing
    // authority. This guest has one installed application and no overrides.
    pub(in crate::java) fn resolve_primary_provider(
        &mut self,
        app: u64,
        authority: &str,
        flags: u32,
    ) -> Result<u64, Error> {
        identity(self, app)?;
        if flags & !(META | URI_PATTERNS) != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported provider query flags".into(),
            ));
        }
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        let Some(entry) = archive
            .providers()?
            .into_iter()
            .find_map(|entry| authority_entry(entry, authority))
        else {
            return Ok(0);
        };
        if !self.component_available(entry.direct_boot_aware)? {
            return Ok(0);
        }
        self.new_provider_info(app, &entry, flags)
    }

    /// Query one enabled provider by dotted class name in the installed primary
    /// package. Supports `GET_META_DATA` and `GET_URI_PERMISSION_PATTERNS`.
    pub fn new_primary_provider_info(
        &mut self,
        application_info: u64,
        class_name: &str,
        flags: u32,
    ) -> Result<u64, Error> {
        let (_, package) = identity(self, application_info)?;
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        if flags & !(META | URI_PATTERNS) != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported provider query flags".into(),
            ));
        }
        for entry in archive.providers()? {
            if binary_name(&package, &entry)? == class_name {
                if !entry.enabled {
                    break;
                }
                return self.new_provider_info(application_info, &entry, flags);
            }
        }
        // ApplicationPackageManager.java:654–675, ComponentName.java:299.
        let msg = format!("ComponentInfo{{{package}/{class_name}}}");
        Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                self,
                throwable::NAME_NOT_FOUND,
                throwable::Message::Text(&msg),
            )?,
        })
    }

    pub(in crate::java) fn new_provider_info(
        &mut self,
        application_info: u64,
        entry: &ProviderEntry,
        flags: u32,
    ) -> Result<u64, Error> {
        if flags & !(META | URI_PATTERNS) != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported provider query flags".into(),
            ));
        }
        let (pkg, package) = identity(self, application_info)?;
        let name = binary_name(&package, entry)?;
        let id = new_default(self, PROVIDER, "Landroid/content/pm/ProviderInfo;")?;
        put_ref(self, id, ITEM, "packageName", STRING, pkg)?;
        text(self, id, ITEM, "name", &name)?;
        put_ref(
            self,
            id,
            COMPONENT,
            "applicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
            application_info,
        )?;
        let process = match entry.process.as_deref() {
            None => match self.java_instances.values[&application_info].fields.get(&(
                APP.into(),
                "processName".into(),
                STRING.into(),
            )) {
                Some(&Value::Reference(0)) => pkg,
                Some(&Value::Reference(id)) => {
                    strings::contents(self, id)?;
                    id
                }
                _ => return Err(invalid("invalid application process")),
            },
            Some(local) if local.starts_with(':') => {
                self.new_string(&format!("{package}{local}"))?
            }
            Some(global) => self.new_string(global)?,
        };
        put_ref(self, id, COMPONENT, "processName", STRING, process)?;
        presentation(self, id, &package, &entry.presentation)?;
        for (owner, field, value) in [
            (COMPONENT, "enabled", entry.enabled),
            (COMPONENT, "exported", entry.exported),
            (COMPONENT, "directBootAware", entry.direct_boot_aware),
            (PROVIDER, "grantUriPermissions", entry.grant_uri_permissions),
            (PROVIDER, "forceUriPermissions", entry.force_uri_permissions),
            (PROVIDER, "multiprocess", entry.multiprocess),
            (PROVIDER, "isSyncable", entry.syncable),
        ] {
            assign(self, id, owner, field, "Z", Value::Boolean(value))?;
        }
        // ComponentResolver.java:298–329 keeps only the first name on
        // the original syncable provider, also used for component queries.
        let authority = match entry.authorities.split_once(';') {
            Some((first, _)) if entry.syncable => first,
            _ => &entry.authorities,
        };
        text(self, id, PROVIDER, "authority", authority)?;
        for (key, permission) in [
            ("readPermission", &entry.read_permission),
            ("writePermission", &entry.write_permission),
        ] {
            if let Some(permission) = permission {
                text(self, id, PROVIDER, key, permission)?;
            }
        }
        assign(
            self,
            id,
            PROVIDER,
            "initOrder",
            "I",
            Value::Int(entry.init_order),
        )?;
        let bits = if entry.visible_to_instant_apps {
            0x10_0000
        } else {
            0
        };
        assign(self, id, PROVIDER, "flags", "I", Value::Int(bits))?;
        // The manifest parser rejects nested path and URI permission rules.
        for (field, ty) in [
            ("pathPermissions", "[Landroid/content/pm/PathPermission;"),
            ("uriPermissionPatterns", "[Landroid/os/PatternMatcher;"),
        ] {
            if field == "pathPermissions" || flags & URI_PATTERNS != 0 {
                let empty = arrays::allocate(self, PROVIDER, ty, 0)?;
                put_ref(self, id, PROVIDER, field, ty, empty)?;
            }
        }
        if flags & META != 0 {
            let metadata = self.new_metadata_bundle(Some(entry))?;
            put_ref(self, id, ITEM, "metaData", "Landroid/os/Bundle;", metadata)?;
        }
        Ok(id)
    }
}
#[cfg(test)]
mod tests;
