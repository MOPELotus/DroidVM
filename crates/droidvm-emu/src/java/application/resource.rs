//! Standalone scalar lookups for static assets without overlays or splits.
//! Android 16 `android_util_AssetManager.cpp` `CopyValue` and AssetManager.java:652–675.
use crate::java::{
    bootstrap,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/util/TypedValue";
const TY: &str = "Landroid/util/TypedValue;";

impl Engine {
    /// Return a fresh guest `TypedValue` for an installed primary APK, using
    /// explicit logical density and Android 16. The isolated asset set has
    /// one Java cookie (1). Only plain strings in this asset set are cached.
    pub fn primary_resource_value(
        &mut self,
        loader: u64,
        resource: u32,
        density: u16,
    ) -> Result<Option<u64>, Error> {
        self.static_resource_value(loader, resource, density, false)
    }

    /// Query the installed framework and primary package in that order.
    /// Requires both tables. Device overlays and runtime IDs are unsupported.
    pub fn framework_and_primary_resource_value(
        &mut self,
        loader: u64,
        resource: u32,
        density: u16,
    ) -> Result<Option<u64>, Error> {
        self.static_resource_value(loader, resource, density, true)
    }

    pub(in crate::java) fn primary_resource_table(
        &self,
        loader: u64,
    ) -> Result<std::sync::Arc<droidvm_apk::resources::Directory>, Error> {
        self.installed_apk_paths(loader)?;
        let prefix = self
            .java_methods
            .app_prefix
            .as_deref()
            .and_then(|s| s.strip_suffix('/'))
            .ok_or_else(|| Error::DeviceProfile("missing primary package".into()))?;
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        let (_, table) = archive.application_resources(
            &prefix.replace('/', "."),
            self.installed_framework_table(loader)?,
        )?;
        Ok(table)
    }

    fn static_resource_value(
        &mut self,
        loader: u64,
        resource: u32,
        density: u16,
        include_framework: bool,
    ) -> Result<Option<u64>, Error> {
        use droidvm_apk::resources::StaticAssets;
        let table = self.primary_resource_table(loader)?;
        let invalid = |error: droidvm_apk::ApkError| Error::DeviceProfile(error.to_string());
        let framework = include_framework
            .then(|| self.framework_resources(loader))
            .transpose()?;
        let mut tables = Vec::with_capacity(2);
        if let Some(system) = framework.as_ref() {
            tables.push(&system.directory);
        }
        tables.push(table.as_ref());
        let assets = StaticAssets::new(&tables).map_err(invalid)?;
        let Some(resolved) = assets.resolve(resource, density, 36).map_err(invalid)? else {
            return Ok(None);
        };
        let value = resolved.value;
        let table = resolved.table;
        let text = if value.kind == 3 {
            Some(table.plain_string(value.data).map_err(invalid)?)
        } else {
            None
        };
        let string = text
            .map(|text| self.resource_pool_string(loader, table.id, value.data, text))
            .transpose()?;
        self.new_typed_value(&value, resolved.cookie, string)
            .map(Some)
    }

    pub(in crate::java) fn new_typed_value(
        &mut self,
        value: &droidvm_apk::resources::ResourceValue,
        cookie: u32,
        string: Option<u64>,
    ) -> Result<u64, Error> {
        let id = bootstrap::new_default(self, OWNER, TY)?;
        self.fill_typed_value(id, value, cookie, string)?;
        Ok(id)
    }

    pub(in crate::java) fn fill_typed_value(
        &mut self,
        id: u64,
        value: &droidvm_apk::resources::ResourceValue,
        cookie: u32,
        string: Option<u64>,
    ) -> Result<(), Error> {
        for (name, number) in [
            ("type", u32::from(value.kind)),
            ("assetCookie", cookie),
            ("data", value.data),
            ("resourceId", value.id),
            ("changingConfigurations", value.changing_configurations()),
            ("density", u32::from(value.density)),
        ] {
            let field = MemberReference {
                owner: TY.into(),
                name: name.into(),
                descriptor: "I".into(),
            };
            fields::write_instance(
                self,
                OWNER,
                "getResourceValue",
                &field,
                0,
                id,
                Operand::Word(number),
            )?;
        }
        // Unsupported entry flags (including USES_FEATURE_FLAGS) are
        // rejected by the decoder, so usesFeatureFlags stays false.
        if let Some(string) = string {
            let field = MemberReference {
                owner: TY.into(),
                name: "string".into(),
                descriptor: "Ljava/lang/CharSequence;".into(),
            };
            fields::write_instance(
                self,
                OWNER,
                "getResourceValue",
                &field,
                2,
                id,
                Operand::Reference(string),
            )?;
        }
        Ok(())
    }
}
