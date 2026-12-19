//! Android 16 AppComponentFactory.java:56–59,73–76,126–130,144–148. Construction precedes attach.
use super::{execute_entry, native_virtual, new_public_instance, Register, Returned};
use crate::java::{
    assignability, class_queries, classes, dex_file, instances::Construction, linking::Dispatch,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const FACTORY: &str = "android/app/AppComponentFactory";
const METHOD: &str = "instantiateApplication";
const SIGNATURE: &str = "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/app/Application;";
const APP: &str = "Landroid/app/Application;";

const SERVICE: &str = "Landroid/app/Service;";
const SERVICE_METHOD: &str = "instantiateService";
const SERVICE_SIGNATURE: &str =
    "(Ljava/lang/ClassLoader;Ljava/lang/String;Landroid/content/Intent;)Landroid/app/Service;";
const PROVIDER: &str = "Landroid/content/ContentProvider;";
const PROVIDER_METHOD: &str = "instantiateProvider";
const PROVIDER_SIGNATURE: &str =
    "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/content/ContentProvider;";
const FACTORY_TYPE: &str = "Landroid/app/AppComponentFactory;";
const LOADER_METHOD: &str = "instantiateClassLoader";
const LOADER_SIGNATURE: &str =
    "(Ljava/lang/ClassLoader;Landroid/content/pm/ApplicationInfo;)Ljava/lang/ClassLoader;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        (LOADER_METHOD, LOADER_SIGNATURE),
        (METHOD, SIGNATURE),
        (PROVIDER_METHOD, PROVIDER_SIGNATURE),
        (SERVICE_METHOD, SERVICE_SIGNATURE),
    ]
    .into_iter()
    .filter(move |_| owner == FACTORY)
    .map(|(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 1,
        code: None,
    })
}

fn unavailable(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(reason.into())
}

fn framework(e: &mut Engine, loader: u64, name: u64, expected: &str) -> Result<u64, Error> {
    let mirror = class_queries::load_class(e, loader, name)?;
    let owner = classes::name(&class_queries::descriptor(e, mirror)?)?;
    // AppComponentFactory.java:73–76 uses Class.newInstance. The default
    // Application constructor (Application.java:233–235) is a framework
    // implementation; APK classes must still run their public DEX constructor.
    let instance = if owner == "android/app/Application" {
        crate::java::bootstrap::new_default(e, &owner, APP)?
    } else {
        new_public_instance(e, &owner)?
    };
    if !assignability::reference(e, instance, expected)? {
        return Err(unavailable("factory result requires ClassCastException"));
    }
    Ok(instance)
}

pub(super) enum Invocation {
    Managed(super::Frame<'static>),
    Framework(u64),
}

pub(super) fn matches_target(target: &MemberReference) -> bool {
    matches!(
        (target.name.as_str(), target.descriptor.as_str()),
        (METHOD, SIGNATURE)
            | (LOADER_METHOD, LOADER_SIGNATURE)
            | (PROVIDER_METHOD, PROVIDER_SIGNATURE)
            | (SERVICE_METHOD, SERVICE_SIGNATURE)
    )
}

pub(super) fn dispatch(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    args: &[Register],
    kind: Dispatch,
) -> Result<Invocation, Error> {
    let Some(Register::Reference(receiver)) = args.first() else {
        return Err(unavailable("invalid application factory receiver"));
    };
    let (owner, index) = crate::java::linking::virtual_method(e, caller, target, *receiver, kind)?;
    if owner != FACTORY {
        return native_virtual::resolved_frame(e, owner, index, args).map(Invocation::Managed);
    }

    let reference = |reg: &Register| match reg {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(unavailable("expected factory reference argument")),
    };
    let (loader, argument) = match args {
        [_, loader, argument] if target.name != SERVICE_METHOD => (loader, argument),
        [_, loader, argument, intent] if target.name == SERVICE_METHOD => {
            if !assignability::reference(e, reference(intent)?, "Landroid/content/Intent;")? {
                return Err(unavailable("invalid service factory intent"));
            }
            (loader, argument)
        }
        _ => return Err(unavailable("invalid application factory arguments")),
    };
    let (loader, argument) = (reference(loader)?, reference(argument)?);
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(unavailable("unexpected application factory declaration"));
    }
    let result = match (target.name.as_str(), target.descriptor.as_str()) {
        (METHOD, SIGNATURE) => framework(e, loader, argument, APP)?,
        (SERVICE_METHOD, SERVICE_SIGNATURE) => framework(e, loader, argument, SERVICE)?,
        (PROVIDER_METHOD, PROVIDER_SIGNATURE) => framework(e, loader, argument, PROVIDER)?,
        (LOADER_METHOD, LOADER_SIGNATURE) => {
            if !assignability::reference(e, loader, "Ljava/lang/ClassLoader;")?
                || !assignability::reference(e, argument, "Landroid/content/pm/ApplicationInfo;")?
            {
                return Err(unavailable("invalid class loader factory arguments"));
            }
            loader
        }
        _ => return Err(unavailable("unknown application factory method")),
    };
    Ok(Invocation::Framework(result))
}

fn call(
    e: &mut Engine,
    factory: u64,
    method: &str,
    signature: &str,
    loader: u64,
    arg: u64,
) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&factory)
        .is_some_and(|v| v.construction == Construction::Complete)
    {
        return Err(unavailable("expected completed application factory"));
    }
    let target = MemberReference {
        owner: FACTORY_TYPE.into(),
        name: method.into(),
        descriptor: signature.into(),
    };
    // ActivityThread passes CreateServiceData.intent, left null by
    // scheduleCreateService even when a later start has an explicit Intent.
    let registers = [factory, loader, arg, 0].map(Register::Reference);
    let args = if method == SERVICE_METHOD {
        &registers[..]
    } else {
        &registers[..3]
    };
    match dispatch(e, "android/app/LoadedApk", &target, args, Dispatch::Virtual)? {
        Invocation::Framework(id) => Ok(id),
        Invocation::Managed(frame) => match execute_entry(frame, Some(e))? {
            Returned::Reference(id) => Ok(id),
            _ => Err(unavailable("factory returned a non-reference")),
        },
    }
}

pub(in crate::java) fn select_loader(
    e: &mut Engine,
    factory: u64,
    loader: u64,
    info: u64,
) -> Result<u64, Error> {
    dex_file::check_bound_loader(e, loader)?;
    let selected = call(e, factory, LOADER_METHOD, LOADER_SIGNATURE, loader, info)?;
    dex_file::check_bound_loader(e, selected)?;
    Ok(selected)
}

impl Engine {
    pub(in crate::java) fn instantiate_service(
        &mut self,
        factory: u64,
        loader: u64,
        name: u64,
    ) -> Result<u64, Error> {
        dex_file::check_bound_loader(self, loader)?;
        if !crate::strings::is_string(self, name) {
            return Err(unavailable("invalid service factory name"));
        }
        let id = call(
            self,
            factory,
            SERVICE_METHOD,
            SERVICE_SIGNATURE,
            loader,
            name,
        )?;
        if id == 0
            || !assignability::reference(self, id, SERVICE)?
            || !self
                .java_instances
                .values
                .get(&id)
                .is_some_and(|o| o.construction == Construction::Complete)
        {
            return Err(unavailable("factory did not return a constructed Service"));
        }
        Ok(id)
    }

    pub(in crate::java) fn instantiate_provider(
        &mut self,
        factory: u64,
        loader: u64,
        binary: &str,
    ) -> Result<u64, Error> {
        dex_file::check_bound_loader(self, loader)?;
        let name = self.new_string(binary)?;
        let id = call(
            self,
            factory,
            PROVIDER_METHOD,
            PROVIDER_SIGNATURE,
            loader,
            name,
        )?;
        if id == 0
            || !assignability::reference(self, id, PROVIDER)?
            || !self
                .java_instances
                .values
                .get(&id)
                .is_some_and(|o| o.construction == Construction::Complete)
        {
            return Err(unavailable(
                "factory did not return a constructed ContentProvider",
            ));
        }
        Ok(id)
    }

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
        if owner != FACTORY {
            let mirror = self.intern_class(&owner)?;
            if class_queries::class_loader(self, mirror)? != loader {
                return Err(unavailable("factory defined by a different loader"));
            }
        }
        let id = call(self, factory, METHOD, SIGNATURE, loader, name)?;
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

#[test]
fn framework_factory_constructs_default_application_through_bound_loader() {
    let mut e = dex_file::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let name = e.new_string("android.app.Application").unwrap();
    let app = framework(&mut e, loader, name, APP).unwrap();
    let instance = &e.java_instances.values[&app];
    assert_eq!(instance.class, "android/app/Application");
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance
        .constructed_owners
        .contains("android/content/ContextWrapper"));
    assert_ne!(app, framework(&mut e, loader, name, APP).unwrap());
    let unrelated = e.new_string("java.lang.Object").unwrap();
    assert!(framework(&mut e, loader, unrelated, APP).is_err());
    e.close_apk_dex(dex).unwrap();
}
