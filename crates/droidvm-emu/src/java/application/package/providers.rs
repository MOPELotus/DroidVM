//! Android 16 ActivityThread.java:7790–7817,8144–8169,8588–8649.
//! Drive the local callbacks only. No AMS publication or outgoing IPC.
use super::{reference, APP, PKG};
use crate::{Engine, Error};

impl Engine {
    /// Run provider callbacks for an already published primary application.
    /// Call once before Application.onCreate. A failed callback leaves its
    /// original side effects in the guest and stops later callbacks.
    pub fn call_primary_provider_callbacks(&mut self, package: u64) -> Result<Vec<u64>, Error> {
        let app = reference(
            self,
            package,
            PKG,
            "mApplication",
            "Landroid/app/Application;",
        )?;
        let main = self.main_looper()?;
        if app == 0 || main == 0 || self.my_looper()? != main {
            return Err(Error::InvalidJavaObject(
                "expected a published primary application on the main looper".into(),
            ));
        }
        if self.java_methods.preferences.unlocked != Some(true) {
            return Err(Error::DeviceProfile(
                "provider selection requires an unlocked guest user".into(),
            ));
        }
        let info = reference(self, package, PKG, "mApplicationInfo", APP)?;
        let entries = self.primary_process_providers()?;
        let mut providers = Vec::with_capacity(entries.len());
        for entry in entries {
            if entry
                .presentation
                .attribution_tags
                .as_ref()
                .is_some_and(|tags| !tags.is_empty())
            {
                return Err(Error::JavaLinkingUnavailable(
                    "provider requires an attribution context".into(),
                ));
            }
            let provider_info = self.new_provider_info(info, &entry, 0)?;
            let instance = self.instantiate_package_provider(package, &entry.name)?;
            self.attach_provider_info(instance, app, provider_info)?;
            providers.push(instance);
        }
        Ok(providers)
    }
}
