use super::{read_ref, throwable, Construction, Engine, Error, Register, Returned, IMPL};
use crate::java::{constructors::assign, instances, values::Value};

pub(super) const MANAGER: &str = "android/app/ApplicationPackageManager";
const INFO: &str = "android/content/pm/PackageInfo";
const PM: &str = "Landroid/content/pm/PackageManager;";
const STRING: &str = "Ljava/lang/String;";

pub(super) fn manager(e: &mut Engine, context: u64) -> Result<Returned, Error> {
    let cached = read_ref(e, context, IMPL, "mPackageManager", PM)?;
    if cached != 0 {
        return Ok(Returned::Reference(cached));
    }
    let id = instances::allocate(e, IMPL, "Landroid/app/ApplicationPackageManager;")?;
    // The single installed package is backed by the engine's verified archive.
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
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

pub(super) fn info(e: &mut Engine, args: &[Register]) -> Result<Returned, Error> {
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
