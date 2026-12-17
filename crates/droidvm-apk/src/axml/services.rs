//! Android 16 ParsedServiceUtils.java:49–195 and ParsedMainComponentUtils.java:64–99.
use super::{
    component::{check_identity, Fields},
    invalid, text_value, walk, ApkError, Attributes,
};

/// Literal service launch attributes. Application and component enablement
/// are kept separate so a disabled application cannot appear launchable.
/// User overrides, intent matching and runtime flags are outside this view.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent manifest flags on ServiceInfo and ComponentInfo"
)]
pub struct ServiceEntry {
    /// Dotted binary class name.
    pub name: String,
    /// Effective process, including the package prefix for private processes.
    pub process: String,
    /// Effective permission after application inheritance or explicit clearing.
    pub permission: Option<String>,
    pub application_enabled: bool,
    pub enabled: bool,
    pub exported: bool,
    pub has_intent_filters: bool,
    pub direct_boot_aware: bool,
    /// Manifest bitmask, with zero denoting `FOREGROUND_SERVICE_TYPE_NONE`.
    pub foreground_service_type: u32,
    pub stop_with_task: bool,
    pub isolated_process: bool,
    pub external_service: bool,
    pub use_app_zygote: bool,
    pub allow_shared_isolated_process: bool,
    pub single_user: bool,
    /// Declared value before the platform feature flag is applied.
    pub system_user_only: bool,
    pub visible_to_instant_apps: bool,
    pub presentation: crate::ComponentPresentation,
    /// Preserve declaration order for keys with identical Java string hashes.
    pub meta_data_order: Vec<String>,
    pub meta_data: std::collections::BTreeMap<String, crate::ComponentValue>,
}

struct Application {
    enabled: bool,
    heavy: bool,
    process: String,
    permission: Option<String>,
}

fn read_package(attrs: &Attributes<'_>) -> Result<String, ApkError> {
    let mut package = None;
    attrs.each(|name, _, a| {
        if name == "package" {
            package = Some(text_value(a, attrs.pool)?);
        }
        Ok(())
    })?;
    let package = package.ok_or_else(|| invalid("missing service package"))?;
    check_identity(attrs, package)?;
    Ok(package.to_owned())
}

fn owned(value: &str, budget: &mut usize) -> Result<String, ApkError> {
    *budget = budget
        .checked_sub(value.len())
        .ok_or_else(|| invalid("service strings exceed limit"))?;
    Ok(value.to_owned())
}

// ComponentParseUtils.java:84–105,119–145. A private process is relative
// to the package even if the application names another default process.
fn process(
    fields: &Fields<'_>,
    package: &str,
    default: &str,
    budget: &mut usize,
) -> Result<String, ApkError> {
    match fields.process(budget)? {
        None => owned(default, budget),
        Some(name) if name.starts_with(':') => Ok(owned(package, budget)? + &name),
        Some(name) => Ok(name),
    }
}

fn service(
    fields: &Fields<'_>,
    package: &str,
    app: &Application,
    budget: &mut usize,
) -> Result<ServiceEntry, ApkError> {
    if fields.values.contains_key("splitName") {
        return Err(invalid("unsupported service splitName"));
    }
    let process = process(fields, package, &app.process, budget)?;
    if app.heavy && process == package {
        return Err(invalid(
            "heavy-weight application with main-process service",
        ));
    }
    // ParsingUtils.java:59–75.
    let raw = fields.class_name(budget)?;
    let name = if raw.starts_with('.') {
        owned(package, budget)? + &raw
    } else if raw.contains('.') {
        raw
    } else {
        owned(package, budget)? + "." + &raw
    };
    let foreground_service_type = match fields.values.get("foregroundServiceType") {
        None => 0,
        Some(&(0x10 | 0x11, value, _)) => value,
        _ => {
            return Err(invalid(
                "expected literal integer android:foregroundServiceType",
            ))
        }
    };
    Ok(ServiceEntry {
        presentation: fields.presentation(budget)?,
        meta_data_order: Vec::new(),
        meta_data: std::collections::BTreeMap::new(),
        name,
        process,
        permission: fields.permission("permission", app.permission.as_deref(), budget)?,
        application_enabled: app.enabled,
        enabled: fields.boolean("enabled", true)?,
        exported: fields.boolean("exported", false)?,
        has_intent_filters: false,
        direct_boot_aware: fields.boolean("directBootAware", false)?,
        foreground_service_type,
        stop_with_task: fields.boolean("stopWithTask", false)?,
        isolated_process: fields.boolean("isolatedProcess", false)?,
        external_service: fields.boolean("externalService", false)?,
        use_app_zygote: fields.boolean("useAppZygote", false)?,
        allow_shared_isolated_process: fields.boolean("allowSharedIsolatedProcess", false)?,
        single_user: fields.boolean("singleUser", false)?,
        system_user_only: fields.boolean("systemUserOnly", false)?,
        visible_to_instant_apps: fields.boolean("visibleToInstantApps", false)?,
    })
}

pub(crate) fn parse(data: &[u8]) -> Result<Vec<ServiceEntry>, ApkError> {
    let mut package = String::new();
    let mut target_sdk = None;
    let mut app = None;
    let mut in_app = false;
    let mut in_service = false;
    let mut metadata = false;
    let mut explicit_exported = false;
    let mut entries = Vec::new();
    let mut budget = 16 * 1024 * 1024;
    walk(data, true, |depth, element, attrs| {
        if depth == 1 {
            in_app = element == "application";
        }
        if depth <= 2 {
            in_service = depth == 2 && in_app && element == "service";
        }
        if depth <= 3 {
            metadata = depth == 3 && in_service && element == "meta-data";
        }
        match depth {
            0 => package = read_package(&attrs)?,
            1 if element == "uses-sdk" => {
                if app.is_some() || target_sdk.is_some() {
                    return Err(invalid("late or duplicate uses-sdk"));
                }
                target_sdk = Some(Fields::read(&attrs)?.target_sdk()?);
            }
            1 if in_app => {
                if app.is_some() {
                    return Err(invalid("duplicate application"));
                }
                let fields = Fields::read(&attrs)?;
                app = Some(Application {
                    enabled: fields.boolean("enabled", true)?,
                    heavy: fields.boolean("cantSaveState", false)?,
                    process: process(&fields, &package, &package, &mut budget)?,
                    permission: fields.permission("permission", None, &mut budget)?,
                });
            }
            2 if in_service => {
                let fields = Fields::read(&attrs)?;
                explicit_exported = fields.values.contains_key("exported");
                let application = app.as_ref().ok_or_else(|| invalid("missing application"))?;
                entries.push(service(&fields, &package, application, &mut budget)?);
            }
            3 if metadata => {
                let entry = entries
                    .last_mut()
                    .ok_or_else(|| invalid("missing service"))?;
                Fields::read(&attrs)?.insert_metadata(
                    &mut entry.meta_data,
                    &mut entry.meta_data_order,
                    &mut budget,
                )?;
            }
            _ if metadata => return Err(invalid("unexpected service meta-data child")),
            3 if in_service && element == "intent-filter" => {
                // ParsedServiceUtils.java:179–193 counts filters even without actions.
                Fields::read(&attrs)?;
                let entry = entries
                    .last_mut()
                    .ok_or_else(|| invalid("missing service"))?;
                entry.has_intent_filters = true;
                if !explicit_exported {
                    if target_sdk.unwrap_or(0) >= 31 {
                        return Err(invalid("target SDK 31+ requires explicit android:exported for filtered service"));
                    }
                    entry.exported = true;
                }
            }
            _ => attrs.each(|_, _, _| Ok(()))?,
        }
        Ok(())
    })?;
    if app.is_none() {
        return Err(invalid("missing application"));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests;
