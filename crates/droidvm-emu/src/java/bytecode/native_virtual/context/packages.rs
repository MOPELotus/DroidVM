use super::{read_ref, throwable, Construction, Engine, Error, Register, Returned, IMPL};
use crate::java::{constructors::assign, instances, values::Value};

pub(super) mod xml;
pub(super) const MANAGER: &str = "android/app/ApplicationPackageManager";
const INFO: &str = "android/content/pm/PackageInfo";
const PM: &str = "Landroid/content/pm/PackageManager;";
const STRING: &str = "Ljava/lang/String;";
const CONTEXT: &str = "Landroid/app/ContextImpl;";
const COMPONENT: &str = "android/content/ComponentName";
const BASE: &str = "android/content/pm/PackageManager";

pub(super) fn manager(e: &mut Engine, context: u64) -> Result<Returned, Error> {
    let cached = read_ref(e, context, IMPL, "mPackageManager", PM)?;
    if cached != 0 {
        return Ok(Returned::Reference(cached));
    }
    // Android 16 ApplicationPackageManager.java:2232–2233,3642. The
    // single-package manager answers from this ContextImpl's installed APK.
    let id =
        crate::java::constructors::class_value::construct(e, &[BASE, MANAGER], |e, id, owner| {
            if owner == MANAGER {
                assign(e, id, owner, "mContext", CONTEXT, Value::Reference(context))?;
            }
            Ok(())
        })?;
    assign(
        e,
        context,
        IMPL,
        "mPackageManager",
        PM,
        Value::Reference(id),
    )?;
    Ok(Returned::Reference(id))
}

pub(super) fn query(
    e: &mut Engine,
    id: u64,
    target: &droidvm_apk::dex::MemberReference,
    args: &[Register],
) -> Result<Returned, Error> {
    if !crate::java::native_methods::check_context_declaration(
        e,
        MANAGER,
        &target.name,
        &target.descriptor,
    )? {
        return Err(Error::InvalidJavaMethod(
            "invalid package manager method".into(),
        ));
    }
    match target.name.as_str() {
        "getPackageInfo" => info(e, args),
        "getXml" => xml::get(e, id, args),
        "getProviderInfo" => component(e, id, args, Engine::new_primary_provider_info),
        "getServiceInfo" => component(e, id, args, Engine::new_primary_service_info),
        "resolveContentProvider" => resolve(e, id, args),
        _ => Err(Error::InvalidJavaMethod(
            "unknown package manager query".into(),
        )),
    }
}

pub(super) fn application_info(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let context = read_ref(e, id, MANAGER, "mContext", CONTEXT)?;
    let loaded = read_ref(e, context, IMPL, "mPackageInfo", "Landroid/app/LoadedApk;")?;
    read_ref(e, loaded, super::PKG, "mApplicationInfo", super::INFO)
}

// ApplicationPackageManager.java:1745–1767. ComputerEngine.java:4787–4800
// separates any user prefix before looking up the authority.
fn resolve(e: &mut Engine, id: u64, args: &[Register]) -> Result<Returned, Error> {
    let [value, Register::Word(flags)] = args else {
        return Err(Error::InvalidJavaMethod(
            "resolveContentProvider arguments".into(),
        ));
    };
    let name = match value {
        Register::Word(0) | Register::Reference(0) => return Ok(Returned::Reference(0)),
        Register::Reference(name) => String::from_utf16(&crate::strings::contents(e, *name)?)
            .map_err(|_| Error::InvalidJavaString("invalid provider authority".into()))?,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "expected a provider authority".into(),
            ))
        }
    };
    // ContentProvider.java:2821–2831,2871–2874. Cross-user resolution
    // requires permission and grant checks outside this package.
    let authority = if let Some((prefix, authority)) = name.rsplit_once('@') {
        let user = prefix
            .parse::<i32>()
            .map_err(|_| Error::JavaLinkingUnavailable("invalid provider user".into()))?;
        if e.application_user_id() != Some(user) {
            return Err(Error::JavaLinkingUnavailable(
                "cross-user provider resolution".into(),
            ));
        }
        authority
    } else {
        &name
    };
    let app = application_info(e, id)?;
    e.resolve_primary_provider(app, authority, *flags)
        .map(Returned::Reference)
}

// ApplicationPackageManager.java:631–674. Both component queries
// throw NameNotFoundException when the requested component is unavailable.
fn component(
    e: &mut Engine,
    id: u64,
    args: &[Register],
    lookup: fn(&mut Engine, u64, &str, u32) -> Result<u64, Error>,
) -> Result<Returned, Error> {
    let [component, Register::Word(flags)] = args else {
        return Err(Error::InvalidJavaMethod(
            "invalid component query arguments".into(),
        ));
    };
    let component = match component {
        Register::Word(0) | Register::Reference(0) => {
            return Err(Error::UncaughtJavaException{object:throwable::null_with_message(e,"Attempt to invoke virtual method 'java.lang.String android.content.ComponentName.toString()' on a null object reference")?});
        }
        Register::Reference(value)
            if e.java_instances.values.get(value).is_some_and(|v| {
                v.class == COMPONENT && v.construction == Construction::Complete
            }) =>
        {
            *value
        }
        _ => {
            return Err(Error::InvalidJavaObject(
                "expected a constructed ComponentName".into(),
            ))
        }
    };
    let package = read_ref(e, component, COMPONENT, "mPackage", STRING)?;
    let class = read_ref(e, component, COMPONENT, "mClass", STRING)?;
    let app = application_info(e, id)?;
    let expected = read_ref(
        e,
        app,
        "android/content/pm/PackageItemInfo",
        "packageName",
        STRING,
    )?;
    let decode = |id| {
        String::from_utf16(&crate::strings::contents(e, id)?)
            .map_err(|_| Error::InvalidJavaString("invalid component name".into()))
    };
    let name = decode(class)?;
    if crate::strings::contents(e, expected)? != crate::strings::contents(e, package)? {
        let message = format!("ComponentInfo{{{}/{name}}}", decode(package)?);
        return Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                e,
                throwable::NAME_NOT_FOUND,
                throwable::Message::Text(&message),
            )?,
        });
    }
    lookup(e, app, &name, *flags).map(Returned::Reference)
}

// ServiceInfo.java:656–658.
pub(super) fn foreground_type(
    e: &Engine,
    id: u64,
    target: &droidvm_apk::dex::MemberReference,
    args: &[Register],
) -> Result<Returned, Error> {
    use crate::java::native_methods::{check_context_declaration, SERVICE_INFO};
    if !args.is_empty()
        || !check_context_declaration(e, SERVICE_INFO, &target.name, &target.descriptor)?
    {
        return Err(Error::InvalidJavaMethod(
            "invalid ServiceInfo getter".into(),
        ));
    }
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete && v.constructed_owners.contains(SERVICE_INFO)
        })
        .ok_or_else(|| Error::InvalidJavaObject("expected constructed ServiceInfo".into()))?;
    match instance.fields.get(&(
        SERVICE_INFO.into(),
        "mForegroundServiceType".into(),
        "I".into(),
    )) {
        Some(Value::Int(value)) => Ok(Returned::Word(*value as u32)),
        _ => Err(Error::InvalidJavaField(
            "missing mForegroundServiceType".into(),
        )),
    }
}

fn info(e: &mut Engine, args: &[Register]) -> Result<Returned, Error> {
    let [Register::Reference(name), Register::Word(_flags)] = args else {
        return Err(Error::InvalidJavaMethod("getPackageInfo arguments".into()));
    };
    let meta = e
        .java_methods
        .archive
        .as_ref()
        .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?
        .package_meta
        .as_ref()
        .map_err(|s| Error::DeviceProfile(s.clone()))?;
    if !crate::strings::contents(e, *name)?
        .iter()
        .copied()
        .eq(meta.package.encode_utf16())
    {
        let object = throwable::from_reference(e, throwable::NAME_NOT_FOUND, *name)?;
        return Err(Error::UncaughtJavaException { object });
    }
    let code = meta.version_code;
    let version = meta.version_name.clone();
    let version = e.new_string(&version)?;
    let id = instances::allocate(e, MANAGER, "Landroid/content/pm/PackageInfo;")?;
    assign(e, id, INFO, "packageName", STRING, Value::Reference(*name))?;
    assign(
        e,
        id,
        INFO,
        "versionName",
        STRING,
        Value::Reference(version),
    )?;
    assign(e, id, INFO, "versionCode", "I", Value::Int(code as i32))?;
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    Ok(Returned::Reference(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::native_virtual::explicit_intent;

    #[test]
    fn package_manager_queries_use_the_originating_context_and_component() {
        let (mut e, _, _, base, op, context) = crate::java::application::context_fixture();
        let Returned::Reference(pm) = manager(&mut e, context).unwrap() else {
            panic!()
        };
        assert_eq!(
            read_ref(&mut e, pm, MANAGER, "mContext", CONTEXT).unwrap(),
            context
        );
        assert!(
            matches!(manager(&mut e,context).unwrap(), Returned::Reference(cached) if cached == pm)
        );
        let target = droidvm_apk::dex::MemberReference {
            owner: PM.into(),
            name: "getProviderInfo".into(),
            descriptor: crate::java::native_methods::PROVIDER_INFO_SIG.into(),
        };
        let lookup = |e: &mut Engine, component| {
            super::super::jni_query(
                e,
                &target,
                pm,
                &[Register::Reference(component), Register::Word(128)],
            )
        };
        assert!(
            matches!(lookup(&mut e,0), Err(Error::UncaughtJavaException {object}) if e.java_instances.values[&object].class == "java/lang/NullPointerException")
        );
        assert!(matches!(
            lookup(&mut e, base),
            Err(Error::InvalidJavaObject(_))
        ));
        let name = e.new_string("example.app.Init").unwrap();
        for package in [op, base] {
            let component =
                instances::allocate(&mut e, COMPONENT, "Landroid/content/ComponentName;").unwrap();
            explicit_intent::initialize(
                &mut e,
                COMPONENT,
                "(Ljava/lang/String;Ljava/lang/String;)V",
                component,
                &[Register::Reference(package), Register::Reference(name)],
            )
            .unwrap();
            let result = lookup(&mut e, component);
            if package == op {
                assert!(
                    matches!(result, Err(Error::UncaughtJavaException {object}) if e.java_instances.values[&object].class == throwable::NAME_NOT_FOUND)
                );
            } else {
                assert!(
                    matches!(result,Err(Error::DeviceProfile(message)) if message=="missing APK snapshot")
                );
            }
        }
    }
}
