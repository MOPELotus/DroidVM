//! Android 16 PackageItemInfo.java:418–425, ComponentInfo.java:287–289,
//! ApplicationPackageManager.java:2499–2521.
use super::{
    application_info, read_ref, throwable, Construction, Engine, Error, Register, Returned,
    CONTEXT, MANAGER, STRING,
};
use crate::java::{
    asset_tables,
    bootstrap::{bundle, log},
    classes,
    native_methods::ITEM,
};
use crate::strings::contents;

fn reference(arg: Register) -> Result<u64, Error> {
    match arg {
        Register::Reference(v) => Ok(v),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod("expected a reference".into())),
    }
}

pub(in crate::java::bytecode::native_virtual::context) fn load(
    e: &mut Engine,
    id: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    let [manager, key] = args else {
        return Err(Error::InvalidJavaMethod("loadXmlMetaData arguments".into()));
    };
    let meta = read_ref(e, id, ITEM, "metaData", "Landroid/os/Bundle;")?;
    if meta == 0 {
        return Ok(Returned::Reference(0));
    }
    let value = bundle::get_int(e, meta, reference(*key)?, 0)?;
    if value == 0 {
        return Ok(Returned::Reference(0));
    }
    let package = read_ref(e, id, ITEM, "packageName", STRING)?;
    let app = match e.java_instances.values[&id].class.as_str() {
        "android/content/pm/ProviderInfo" | "android/content/pm/ServiceInfo" => read_ref(
            e,
            id,
            "android/content/pm/ComponentInfo",
            "applicationInfo",
            super::super::INFO,
        )?,
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported getApplicationInfo override".into(),
            ))
        }
    };
    let pm = reference(*manager)?;
    if pm == 0 {
        return Err(Error::UncaughtJavaException{object:throwable::null_with_message(e,"Attempt to invoke virtual method 'android.content.res.XmlResourceParser android.content.pm.PackageManager.getXml(java.lang.String, int, android.content.pm.ApplicationInfo)' on a null object reference")?});
    }
    if !e
        .java_instances
        .values
        .get(&pm)
        .is_some_and(|v| v.class == MANAGER && v.construction == Construction::Complete)
    {
        return Err(Error::JavaLinkingUnavailable(
            "unsupported PackageManager.getXml override".into(),
        ));
    }
    open(e, pm, package, value as u32, app)
}

pub(super) fn get(e: &mut Engine, id: u64, args: &[Register]) -> Result<Returned, Error> {
    let [package, Register::Word(res), app] = args else {
        return Err(Error::InvalidJavaMethod("getXml arguments".into()));
    };
    open(e, id, reference(*package)?, *res, reference(*app)?)
}

fn open(e: &mut Engine, id: u64, package: u64, res: u32, app: u64) -> Result<Returned, Error> {
    let installed = application_info(e, id)?;
    if app == 0 {
        let expected = read_ref(e, installed, ITEM, "packageName", STRING)?;
        if package == 0 || contents(e, package)? != contents(e, expected)? {
            return Ok(Returned::Reference(0));
        }
    } else if app != installed {
        return Err(Error::JavaLinkingUnavailable(
            "external application resources".into(),
        ));
    }
    let context = read_ref(e, id, MANAGER, "mContext", CONTEXT)?;
    let wrapper = e.context_resources(context)?;
    match asset_tables::xml::open(e, wrapper, res) {
        Err(Error::UncaughtJavaException { object })
            if e.java_instances.values[&object].class == throwable::RESOURCE_NOT_FOUND =>
        {
            classes::initialize_engine(e, log::OWNER, e.current_tid)?;
            let tag = e.new_string("PackageManager")?;
            let name = if package == 0 {
                "null".into()
            } else {
                String::from_utf16_lossy(&contents(e, package)?)
            };
            let text = e.new_string(&format!(
                "Failure retrieving xml 0x{res:x} in package {name}"
            ))?;
            log::invoke(e, "w", tag, text, Some(object))?;
            Ok(Returned::Reference(0))
        }
        result => result.map(Returned::Reference),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::new_default, constructors::assign, values::Value};
    use droidvm_apk::dex::MemberReference;

    #[test]
    fn inherited_metadata_loader_skips_manager_for_missing_bundle_or_key() {
        let (mut e, ..) = crate::java::application::context_fixture();
        let ty = "Landroid/content/pm/ProviderInfo;";
        let provider = new_default(&mut e, "android/content/pm/ProviderInfo", ty).unwrap();
        let key = e.new_string("paths").unwrap();
        let target = MemberReference {
            owner: ty.into(),
            name: "loadXmlMetaData".into(),
            descriptor: crate::java::native_methods::LOAD_XML.into(),
        };
        for meta in [0, e.new_empty_bundle().unwrap()] {
            assign(
                &mut e,
                provider,
                ITEM,
                "metaData",
                "Landroid/os/Bundle;",
                Value::Reference(meta),
            )
            .unwrap();
            let result = super::super::super::jni_query(
                &mut e,
                &target,
                provider,
                &[Register::Word(0), Register::Reference(key)],
            );
            assert!(matches!(result.unwrap(), Returned::Reference(0)));
        }
    }

    #[test]
    fn missing_application_without_info_returns_null_before_resource_lookup() {
        let (mut e, _, _, _, _, context) = crate::java::application::context_fixture();
        let Returned::Reference(pm) = super::super::manager(&mut e, context).unwrap() else {
            panic!()
        };
        let missing = e.new_string("other.example").unwrap();
        let args = [
            Register::Reference(missing),
            Register::Word(0x7f01_0001),
            Register::Word(0),
        ];
        assert!(matches!(
            get(&mut e, pm, &args).unwrap(),
            Returned::Reference(0)
        ));
    }
}
