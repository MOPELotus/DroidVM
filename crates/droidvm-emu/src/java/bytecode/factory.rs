//! Android 16 AppComponentFactory.java:73–76. Construction precedes attach.
use super::{execute_entry, native_virtual, new_public_instance, Register, Returned};
use crate::java::{
    assignability, class_queries, classes, dex_file, instances::Construction, linking::Dispatch,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const FACTORY: &str = "android/app/AppComponentFactory";
const METHOD: &str = "instantiateApplication";
const SIGNATURE: &str = "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/app/Application;";
const APP: &str = "Landroid/app/Application;";

fn unavailable(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(reason.into())
}

fn framework(e: &mut Engine, loader: u64, name: u64) -> Result<u64, Error> {
    let mirror = class_queries::load_class(e, loader, name)?;
    let owner = classes::name(&class_queries::descriptor(e, mirror)?)?;
    let instance = new_public_instance(e, &owner)?;
    if !assignability::reference(e, instance, APP)? {
        return Err(unavailable("factory result requires ClassCastException"));
    }
    Ok(instance)
}

pub(super) fn invoke_super(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if target.owner != "Landroid/app/AppComponentFactory;"
        || target.name != METHOD
        || target.descriptor != SIGNATURE
    {
        return Ok(None);
    }
    // Do not skip an override between this caller and the framework.
    if !e.java_methods.classes.get(caller).is_some_and(|c| {
        c.source.is_some() && c.definition.parent.as_deref() == Some(&target.owner)
    }) || receiver == 0
        || !assignability::reference(e, receiver, &format!("L{caller};"))?
    {
        return Err(unavailable("invalid application factory super call"));
    }
    let [Register::Reference(loader), Register::Reference(name)] = args else {
        return Err(unavailable("invalid application factory arguments"));
    };
    Ok(Some(Returned::Reference(framework(e, *loader, *name)?)))
}

impl Engine {
    /// Invoke a constructed manifest factory on the bound primary APK.
    /// The returned instance has not been attached to a Context or published.
    pub fn instantiate_manifest_application(
        &mut self,
        factory: u64,
        loader: u64,
    ) -> Result<u64, Error> {
        dex_file::check_bound_loader(self, loader)?;
        let owner = self
            .java_instances
            .values
            .get(&factory)
            .filter(|v| v.construction == Construction::Complete)
            .ok_or_else(|| unavailable("expected completed application factory"))?
            .class
            .clone();
        let declared = self.resolve_app_component_factory_class()?;
        if declared.as_deref().unwrap_or(FACTORY) != owner {
            return Err(unavailable("factory differs from manifest"));
        }
        let binary = self.manifest_application_name()?.replace('/', ".");
        let name = self.new_string(&binary)?;
        if owner == FACTORY {
            return framework(self, loader, name);
        }
        let mirror = self.intern_class(&owner)?;
        if class_queries::class_loader(self, mirror)? != loader {
            return Err(unavailable("factory defined by a different loader"));
        }
        let target = MemberReference {
            owner: format!("L{owner};"),
            name: METHOD.into(),
            descriptor: SIGNATURE.into(),
        };
        let args = [factory, loader, name].map(Register::Reference);
        let frame = native_virtual::managed(self, FACTORY, &target, &args, Dispatch::Virtual)?;
        let Returned::Reference(id) = execute_entry(frame, Some(self))? else {
            return Err(unavailable("factory returned a non-reference"));
        };
        if id == 0
            || !assignability::reference(self, id, APP)?
            || !self
                .java_instances
                .values
                .get(&id)
                .is_some_and(|v| v.construction == Construction::Complete)
        {
            return Err(unavailable(
                "factory did not return a constructed Application",
            ));
        }
        Ok(id)
    }
}
