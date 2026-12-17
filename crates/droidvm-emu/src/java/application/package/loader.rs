//! LoadedApk.java:273–282,1042–1048,1087–1094 with an already installed
//! primary loader. No instrumentation, extra paths or process registration.
use super::{member, reference, APP, INFO, PKG, STRING};
use crate::java::{
    bytecode, class_queries, dex_file,
    fields::{self, Operand},
};
use crate::{Engine, Error};
const LOADER: &str = "Ljava/lang/ClassLoader;";
const FACTORY: &str = "Landroid/app/AppComponentFactory;";
const METHOD: &str = "instantiateClassLoader";
const SIGNATURE: &str =
    "(Ljava/lang/ClassLoader;Landroid/content/pm/ApplicationInfo;)Ljava/lang/ClassLoader;";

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

// AppComponentFactory.java:56–59 returns the supplied loader. Only use
// this implementation if no class in the actual hierarchy overrides it.
fn select(e: &mut Engine, factory: u64, loader: u64, info: u64) -> Result<u64, Error> {
    let copy = e.copy_application_info(info)?;
    let obj = e
        .java_instances
        .values
        .get(&factory)
        .ok_or_else(|| invalid("missing factory receiver"))?;
    let mut class = obj.class.clone();
    for _ in 0..128 {
        if class == super::super::FACTORY {
            if !crate::java::assignability::reference(e, copy, APP)? {
                return Err(invalid("invalid application info copy"));
            }
            return Ok(loader);
        }
        let definition = &e
            .java_methods
            .classes
            .get(&class)
            .ok_or_else(|| invalid("unresolved factory superclass"))?
            .definition;
        if definition
            .methods
            .iter()
            .any(|m| m.name == METHOD && m.descriptor == SIGNATURE)
        {
            return Err(invalid(
                "custom instantiateClassLoader requires DEX dispatch",
            ));
        }
        class = crate::java::classes::name(
            definition
                .parent
                .as_deref()
                .ok_or_else(|| invalid("factory has no framework parent"))?,
        )?;
    }
    Err(invalid("excessive factory hierarchy"))
}

impl Engine {
    /// Build a detached package around an already bound single-APK loader.
    /// This models factory selection only, without creating a process, shared
    /// library namespace, resources or an application context.
    pub fn new_detached_primary_package(&mut self, loader: u64) -> Result<u64, Error> {
        let info = self.new_primary_application_info(loader)?;
        self.primary_package_for_thread(loader, info, 0)
    }

    pub(in crate::java) fn primary_package_for_thread(
        &mut self,
        loader: u64,
        info: u64,
        thread: u64,
    ) -> Result<u64, Error> {
        let pkg = self.code_package(info, thread)?;
        write(self, pkg, "mDefaultClassLoader", LOADER, loader)?;
        let factory = factory(self, pkg, info, loader)?;
        write(self, pkg, "mAppComponentFactory", FACTORY, factory)?;
        let selected = select(self, factory, loader, info)?;
        dex_file::check_bound_loader(self, selected)?;
        write(self, pkg, "mClassLoader", LOADER, selected)?;
        Ok(pkg)
    }

    /// Instantiate the application with the package's selected loader and
    /// factory. This stops before attach and package-cache publication.
    pub fn instantiate_package_application(&mut self, pkg: u64) -> Result<u64, Error> {
        let loader = reference(self, pkg, PKG, "mClassLoader", LOADER)?;
        let factory = reference(self, pkg, PKG, "mAppComponentFactory", FACTORY)?;
        self.instantiate_manifest_application(factory, loader)
    }
}
