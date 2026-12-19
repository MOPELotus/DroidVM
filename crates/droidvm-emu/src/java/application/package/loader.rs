//! LoadedApk.java:273–282,1042–1048,1087–1094 with an already installed
//! primary loader. No instrumentation, extra paths or process registration.
use super::{member, reference, INFO, PKG, STRING};
use crate::java::{
    bytecode, class_queries,
    fields::{self, Operand},
};
use crate::{Engine, Error};
const LOADER: &str = "Ljava/lang/ClassLoader;";
const FACTORY: &str = "Landroid/app/AppComponentFactory;";
fn invalid(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(reason.into())
}

fn write(e: &mut Engine, pkg: u64, key: &str, ty: &str, value: u64) -> Result<(), Error> {
    fields::write_instance(
        e,
        PKG,
        "createOrUpdateClassLoaderLocked",
        &member(PKG, key, ty),
        2,
        pkg,
        Operand::Reference(value),
    )
}

fn factory(e: &mut Engine, pkg: u64, info: u64, loader: u64) -> Result<u64, Error> {
    let name = reference(e, info, INFO, "appComponentFactory", STRING)?;
    if name == 0 {
        return reference(e, pkg, PKG, "mAppComponentFactory", FACTORY);
    }
    let mirror = class_queries::load_class(e, loader, name)?;
    let expected = e
        .resolve_app_component_factory_class()?
        .ok_or_else(|| invalid("missing manifest factory"))?;
    if e.intern_class(&expected)? != mirror || class_queries::class_loader(e, mirror)? != loader {
        return Err(invalid("factory resolved outside the primary loader"));
    }
    bytecode::new_public_instance(e, &expected)
}

impl Engine {
    /// Build a detached package around an already bound single-APK loader.
    /// This models factory selection only, without creating a process, shared
    /// library namespace, resources or an application context.
    pub fn new_detached_primary_package(&mut self, loader: u64) -> Result<u64, Error> {
        let info = self.new_primary_application_info(loader)?;
        let pkg = self.code_package(info, 0)?;
        self.install_primary_loader(pkg, loader, info)?;
        Ok(pkg)
    }

    pub(in crate::java) fn install_primary_loader(
        &mut self,
        pkg: u64,
        loader: u64,
        info: u64,
    ) -> Result<(), Error> {
        write(self, pkg, "mDefaultClassLoader", LOADER, loader)?;
        let factory = factory(self, pkg, info, loader)?;
        write(self, pkg, "mAppComponentFactory", FACTORY, factory)?;
        // LoadedApk.java:1087–1094. Do not expose the package's own
        // ApplicationInfo to mutations by a custom class loader factory.
        let copy = self.copy_application_info(info)?;
        let selected = bytecode::factory::select_loader(self, factory, loader, copy)?;
        write(self, pkg, "mClassLoader", LOADER, selected)
    }

    /// ActivityThread.java:8627–8632. The caller supplies the selected
    /// ProviderInfo.name in binary notation. This step does not attach it.
    pub fn instantiate_package_provider(
        &mut self,
        pkg: u64,
        class_name: &str,
    ) -> Result<u64, Error> {
        let loader = reference(self, pkg, PKG, "mClassLoader", LOADER)?;
        let factory = reference(self, pkg, PKG, "mAppComponentFactory", FACTORY)?;
        self.instantiate_provider(factory, loader, class_name)
    }

    /// ActivityThread.java:5240–5256. Preserve the guest name reference
    /// through the package's actual factory and pass the null creation Intent.
    /// This constructor-only step does not attach or start the service.
    pub fn instantiate_package_service(&mut self, pkg: u64, name: u64) -> Result<u64, Error> {
        let loader = reference(self, pkg, PKG, "mClassLoader", LOADER)?;
        let factory = reference(self, pkg, PKG, "mAppComponentFactory", FACTORY)?;
        self.instantiate_service(factory, loader, name)
    }

    /// Instantiate the application with the package's selected loader and
    /// factory. This stops before attach and package-cache publication.
    pub fn instantiate_package_application(&mut self, pkg: u64) -> Result<u64, Error> {
        let loader = reference(self, pkg, PKG, "mClassLoader", LOADER)?;
        let factory = reference(self, pkg, PKG, "mAppComponentFactory", FACTORY)?;
        self.instantiate_manifest_application(factory, loader)
    }
}
