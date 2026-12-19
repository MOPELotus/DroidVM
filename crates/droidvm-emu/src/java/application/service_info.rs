//! Android 16 ComputerEngine.java:1819–1851, PackageInfoUtils.java:635–666,
//! 885–919. Only the installed application's own components are visible.
use super::provider_info::{identity, presentation, put_ref, text, COMPONENT, ITEM, META, STRING};
use crate::java::{
    bootstrap::new_default,
    constructors::{assign, throwable},
    native_methods::SERVICE_INFO,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::ServiceEntry;

// ParsedServiceUtils.java:94–120 and ServiceInfo.java:51–117.
fn service_flags(entry: &ServiceEntry) -> Result<i32, Error> {
    if entry.system_user_only {
        return Err(Error::JavaLinkingUnavailable(
            "systemUserOnly service feature flag".into(),
        ));
    }
    Ok([
        (entry.stop_with_task, 1),
        (entry.isolated_process, 2),
        (entry.external_service, 4),
        (entry.use_app_zygote, 8),
        (entry.allow_shared_isolated_process, 16),
        (entry.visible_to_instant_apps, 0x10_0000),
        (entry.single_user, 0x4000_0000),
    ]
    .into_iter()
    .filter_map(|(set, bit)| set.then_some(bit))
    .fold(0, |a, b| a | b))
}

impl Engine {
    /// Query an installed service by dotted binary name for the current
    /// guest user. Supports zero flags and `GET_META_DATA`.
    pub fn new_primary_service_info(
        &mut self,
        app: u64,
        class_name: &str,
        flags: u32,
    ) -> Result<u64, Error> {
        if flags & !META != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported service query flags".into(),
            ));
        }
        let (pkg, package) = identity(self, app)?;
        if let Some(entry) = self.matching_service(class_name)? {
            return self.service_info(app, pkg, &package, &entry, flags);
        }
        let message = format!("ComponentInfo{{{package}/{class_name}}}");
        Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                self,
                throwable::NAME_NOT_FOUND,
                throwable::Message::Text(&message),
            )?,
        })
    }

    fn matching_service(&self, class_name: &str) -> Result<Option<ServiceEntry>, Error> {
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        // ComponentResolver.java:383–388,1594–1595 replaces earlier
        // components with the same ComponentName before user filtering.
        let entry = archive
            .services()?
            .into_iter()
            .rev()
            .find(|s| s.name == class_name);
        if let Some(entry) = entry {
            if entry.application_enabled
                && entry.enabled
                && self.component_available(entry.direct_boot_aware)?
            {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    // Unlike PackageManager.getServiceInfo, the internal resolver can
    // return no match without constructing a guest NameNotFoundException.
    pub(in crate::java) fn resolve_local_service(
        &mut self,
        app: u64,
        class_name: &str,
    ) -> Result<Option<(u64, ServiceEntry)>, Error> {
        let (pkg, package) = identity(self, app)?;
        let Some(entry) = self.matching_service(class_name)? else {
            return Ok(None);
        };
        let id = self.service_info(app, pkg, &package, &entry, 0)?;
        Ok(Some((id, entry)))
    }

    // A host-delivered request still has to identify a declared and
    // currently visible component of the actual bound application.
    pub(in crate::java) fn validate_scheduled_service_info(
        &self,
        app: u64,
        id: u64,
    ) -> Result<(), Error> {
        let invalid = || Error::InvalidJavaObject("invalid scheduled ServiceInfo".into());
        let (_, package) = identity(self, app)?;
        let obj = self
            .java_instances
            .values
            .get(&id)
            .filter(|o| {
                o.class == SERVICE_INFO
                    && o.construction == crate::java::instances::Construction::Complete
            })
            .ok_or_else(invalid)?;
        let get = |owner: &str, name: &str, ty: &str| {
            obj.fields
                .get(&(owner.into(), name.into(), ty.into()))
                .ok_or_else(invalid)
        };
        let string = |owner: &str, name: &str| {
            let &Value::Reference(string) = get(owner, name, STRING)? else {
                return Err(invalid());
            };
            String::from_utf16(&crate::strings::contents(self, string)?).map_err(|_| invalid())
        };
        let name = string(ITEM, "name")?;
        let entry = self.matching_service(&name)?.ok_or_else(invalid)?;
        if string(ITEM, "packageName")? != package
            || entry.process != package
            || string(COMPONENT, "processName")? != entry.process
            || get(
                COMPONENT,
                "applicationInfo",
                "Landroid/content/pm/ApplicationInfo;",
            )? != &Value::Reference(app)
            || get(COMPONENT, "enabled", "Z")? != &Value::Boolean(true)
            || get(COMPONENT, "exported", "Z")? != &Value::Boolean(entry.exported)
            || get(COMPONENT, "directBootAware", "Z")? != &Value::Boolean(entry.direct_boot_aware)
            || get(SERVICE_INFO, "flags", "I")? != &Value::Int(service_flags(&entry)?)
            || get(SERVICE_INFO, "mForegroundServiceType", "I")?
                != &Value::Int(entry.foreground_service_type as i32)
            || get(SERVICE_INFO, "permission", STRING)? != &Value::Reference(0)
            || entry.permission.is_some()
            || entry.isolated_process
            || entry.external_service
            || entry.single_user
            || entry.use_app_zygote
            || entry.allow_shared_isolated_process
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn service_info(
        &mut self,
        app: u64,
        pkg: u64,
        package: &str,
        entry: &ServiceEntry,
        flags: u32,
    ) -> Result<u64, Error> {
        let bits = service_flags(entry)?;
        let id = new_default(self, SERVICE_INFO, "Landroid/content/pm/ServiceInfo;")?;
        put_ref(self, id, ITEM, "packageName", STRING, pkg)?;
        text(self, id, ITEM, "name", &entry.name)?;
        put_ref(
            self,
            id,
            COMPONENT,
            "applicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
            app,
        )?;
        text(self, id, COMPONENT, "processName", &entry.process)?;
        presentation(self, id, package, &entry.presentation)?;
        for (field, value) in [
            ("enabled", entry.enabled),
            // ScanPackageUtils.java:949–952 and PackageImpl.java:3111–3117
            // clear exported for single-user services of unprivileged apps.
            ("exported", entry.exported && !entry.single_user),
            ("directBootAware", entry.direct_boot_aware),
        ] {
            assign(self, id, COMPONENT, field, "Z", Value::Boolean(value))?;
        }
        if let Some(permission) = &entry.permission {
            text(self, id, SERVICE_INFO, "permission", permission)?;
        }
        assign(self, id, SERVICE_INFO, "flags", "I", Value::Int(bits))?;
        assign(
            self,
            id,
            SERVICE_INFO,
            "mForegroundServiceType",
            "I",
            Value::Int(entry.foreground_service_type as i32),
        )?;
        if flags & META != 0 {
            let bundle = self.component_metadata(&entry.meta_data_order, &entry.meta_data)?;
            put_ref(self, id, ITEM, "metaData", "Landroid/os/Bundle;", bundle)?;
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_boot_and_query_flags_do_not_assume_an_unlocked_user() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        assert!(e.component_available(false).is_err());
        assert!(e.component_available(true).unwrap());
        e.configure_guest_user_unlocking_or_unlocked(false).unwrap();
        assert!(!e.component_available(false).unwrap());
        assert!(e.component_available(true).unwrap());
        let app = new_default(
            &mut e,
            "android/content/pm/ApplicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
        )
        .unwrap();
        text(&mut e, app, ITEM, "packageName", "example.app").unwrap();
        for mask in [1, 0x800, META | 1, u32::MAX] {
            assert!(
                matches!(e.new_primary_service_info(app,"example.app.Upload",mask),Err(Error::JavaLinkingUnavailable(message)) if message=="unsupported service query flags")
            );
        }
        for mask in [0, META] {
            assert!(
                matches!(e.new_primary_service_info(app,"example.app.Upload",mask),Err(Error::DeviceProfile(message)) if message=="missing APK snapshot")
            );
        }
    }

    #[test]
    fn regular_install_hides_a_single_user_service_but_preserves_its_flags() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let app = new_default(
            &mut e,
            "android/content/pm/ApplicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
        )
        .unwrap();
        text(&mut e, app, ITEM, "packageName", "example.app").unwrap();
        let (pkg, package) = identity(&e, app).unwrap();
        let mut entry = ServiceEntry {
            name: "example.app.Upload".into(),
            process: "example.app:worker".into(),
            permission: None,
            application_enabled: true,
            enabled: true,
            exported: true,
            has_intent_filters: false,
            direct_boot_aware: true,
            foreground_service_type: 0x4000_0001,
            stop_with_task: true,
            isolated_process: false,
            external_service: false,
            use_app_zygote: false,
            allow_shared_isolated_process: false,
            single_user: true,
            system_user_only: false,
            visible_to_instant_apps: true,
            presentation: droidvm_apk::ComponentPresentation::default(),
            meta_data_order: vec![],
            meta_data: std::collections::BTreeMap::new(),
        };
        let id = e.service_info(app, pkg, &package, &entry, META).unwrap();
        let fields = &e.java_instances.values[&id].fields;
        for (owner, name, ty, value) in [
            (COMPONENT, "exported", "Z", Value::Boolean(false)),
            (COMPONENT, "directBootAware", "Z", Value::Boolean(true)),
            (
                COMPONENT,
                "applicationInfo",
                "Landroid/content/pm/ApplicationInfo;",
                Value::Reference(app),
            ),
            (SERVICE_INFO, "flags", "I", Value::Int(0x4010_0001)),
            (SERVICE_INFO, "permission", STRING, Value::Reference(0)),
            (
                SERVICE_INFO,
                "mForegroundServiceType",
                "I",
                Value::Int(0x4000_0001),
            ),
            (ITEM, "metaData", "Landroid/os/Bundle;", Value::Reference(0)),
        ] {
            assert_eq!(fields[&(owner.into(), name.into(), ty.into())], value);
        }
        entry.system_user_only = true;
        assert!(service_flags(&entry).is_err());
    }
}
