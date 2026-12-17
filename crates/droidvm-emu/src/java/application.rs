//! Resolve manifest declarations without running the application or its factory.
use super::{archive, assignability};
mod info;
mod provider_info;
#[cfg(test)]
pub(in crate::java) use package::context_fixture;
mod package;
mod resource;
mod storage;
use crate::{Engine, Error};
pub use package::ApplicationContextInputs;
pub use storage::ApplicationDirectories;

const APPLICATION: &str = "android/app/Application";
const FACTORY: &str = "android/app/AppComponentFactory";

fn manifest_name(prefix: &str, name: Option<&str>) -> Result<String, Error> {
    let Some(name) = name else {
        return Ok(APPLICATION.into());
    };
    // Android buildClassName expands a leading dot or an unqualified name.
    // Keep fully qualified external packages (including nested classes).
    let (base, suffix) = match name.strip_prefix('.') {
        Some(relative) => (prefix, relative),
        None if !name.contains('.') => (prefix, name),
        None => ("", name),
    };
    if suffix.split('.').any(str::is_empty)
        || suffix.contains(['/', ';', '[', '\0'])
        || suffix.contains(char::is_whitespace)
    {
        return Err(Error::DeviceProfile(
            "invalid manifest component name".into(),
        ));
    }
    Ok(format!("{base}{}", suffix.replace('.', "/")))
}

impl Engine {
    /// Construct the declared APK factory in isolation. A missing declaration
    /// selects DEFAULT. Loading errors remain visible to the lifecycle caller.
    pub fn instantiate_manifest_factory(&mut self) -> Result<u64, Error> {
        if let Some(name) = self.resolve_app_component_factory_class()? {
            return super::bytecode::new_public_instance(self, &name);
        }
        super::classes::initialize_engine(self, FACTORY, self.current_tid)?;
        let key = ("DEFAULT".into(), format!("L{FACTORY};"));
        match self.java_methods.classes[FACTORY].fields.get(&key) {
            Some(super::values::Value::Reference(id)) if *id != 0 => Ok(*id),
            _ => Err(Error::InvalidJavaMethod(
                "missing default application factory".into(),
            )),
        }
    }

    fn application_entry(&self) -> Result<(&str, droidvm_apk::ApplicationEntry), Error> {
        let methods = &self.java_methods;
        let prefix = methods
            .app_prefix
            .as_deref()
            .ok_or_else(|| Error::DeviceProfile("no supported application loader".into()))?;
        let entry = methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?
            .application_entry()?;
        Ok((prefix, entry))
    }

    // Scope cold application lookups outside the package to the explicit
    // entry points that this VM already resolves from the primary APK.
    pub(super) fn declares_entry_point(&self, owner: &str) -> Result<bool, Error> {
        let (prefix, entry) = self.application_entry()?;
        if let Some(name) = entry.name.as_deref() {
            if manifest_name(prefix, Some(name))? == owner {
                return Ok(true);
            }
        }
        match entry.app_component_factory.as_deref() {
            Some(name) => Ok(manifest_name(prefix, Some(name))? == owner),
            None => Ok(false),
        }
    }

    fn resolve_manifest_class(&mut self, name: String, base: &str) -> Result<String, Error> {
        archive::ensure_loaded(self, &name)?;
        if !assignability::subtype(self, &name, base)? {
            return Err(Error::DeviceProfile(format!(
                "manifest class {name} does not extend {base}"
            )));
        }
        Ok(name)
    }

    pub(super) fn manifest_application_name(&self) -> Result<String, Error> {
        let (prefix, entry) = self.application_entry()?;
        manifest_name(prefix, entry.name.as_deref())
    }

    /// Return the declared application class in JVM internal
    /// notation. This neither selects a process nor constructs the instance.
    /// A custom `AppComponentFactory` can still change the runtime class.
    pub fn resolve_application_class(&mut self) -> Result<String, Error> {
        let name = self.manifest_application_name()?;
        self.resolve_manifest_class(name, APPLICATION)
    }

    /// Resolve the declared `AppComponentFactory` without initializing it.
    /// An omitted declaration returns `None`. Loading errors remain visible
    /// so the caller can distinguish them from an absent attribute.
    pub fn resolve_app_component_factory_class(&mut self) -> Result<Option<String>, Error> {
        let (prefix, entry) = self.application_entry()?;
        let Some(factory) = entry.app_component_factory.as_deref() else {
            return Ok(None);
        };
        let name = manifest_name(prefix, Some(factory))?;
        self.resolve_manifest_class(name, FACTORY).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_names_follow_manifest_package_rules() {
        let resolve = |name| manifest_name("org/example/", name);
        assert_eq!(resolve(None).unwrap(), APPLICATION);
        for (name, expected) in [
            (".app.Start", "org/example/app/Start"),
            ("Start", "org/example/Start"),
            ("com.other.Start", "com/other/Start"),
        ] {
            assert_eq!(resolve(Some(name)).unwrap(), expected);
        }
        for name in [".", "..", "a..b", ".a.", "a/b", "a;b", "a[b", "a\0b", "a b"] {
            assert!(
                matches!(resolve(Some(name)), Err(Error::DeviceProfile(_))),
                "accepted {name:?}"
            );
        }
    }
}
