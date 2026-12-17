//! LoadedApk.java:1373–1392, one installed package and a supplied static
//! `ResourcesImpl`. This does not populate global `ResourcesManager` key caches.
use super::{member, reference, PKG};
use crate::java::{
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
const TY: &str = "Landroid/content/res/Resources;";
const COMPAT: &str = "Landroid/content/res/CompatibilityInfo;";

fn verify_package(e: &mut Engine, pkg: u64) -> Result<u64, Error> {
    let loader = reference(e, pkg, PKG, "mClassLoader", "Ljava/lang/ClassLoader;")?;
    let key = e.primary_resources_key(pkg)?;
    let keys = e.resource_apk_keys(key)?;
    let &[only] = keys.as_slice() else {
        return Err(Error::JavaLinkingUnavailable(
            "expected one primary resource path".into(),
        ));
    };
    let path = e.resource_apk_load_path(only)?;
    let (installed, _) = e.installed_apk_paths(loader)?;
    if !crate::strings::contents(e, path)?
        .iter()
        .copied()
        .eq(installed.encode_utf16())
    {
        return Err(Error::InvalidJavaObject(
            "resource path differs from loader".into(),
        ));
    }
    let obj = &e.java_instances.values[&key];
    let compat = &obj.fields[&(obj.class.clone(), "mCompatInfo".into(), COMPAT.into())];
    let default = &e.java_methods.classes["android/content/res/CompatibilityInfo"].fields
        [&("DEFAULT_COMPATIBILITY_INFO".into(), COMPAT.into())];
    if compat != default || *compat == Value::Reference(0) {
        return Err(Error::JavaLinkingUnavailable(
            "non-default resource compatibility".into(),
        ));
    }
    Ok(loader)
}

impl Engine {
    /// Return the cached package wrapper, resolving its initial static tables
    /// only on a miss. No activity token, split APKs or alternate displays.
    pub fn static_package_resources(
        &mut self,
        pkg: u64,
        implementation: u64,
        register_paths: bool,
    ) -> Result<u64, Error> {
        let cached = reference(self, pkg, PKG, "mResources", TY)?;
        if cached != 0 {
            return Ok(cached);
        }
        let loader = verify_package(self, pkg)?;
        let wrapper =
            self.new_static_application_resources(loader, implementation, register_paths)?;
        fields::write_instance(
            self,
            PKG,
            "getResources",
            &member(PKG, "mResources", TY),
            2,
            pkg,
            Operand::Reference(wrapper),
        )?;
        Ok(wrapper)
    }
}
