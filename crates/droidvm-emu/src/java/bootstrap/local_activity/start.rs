//! Android 16 ActivityManagerService.java:13705–13759 and
//! ActiveServices.java:945–977,4750–5095. Same-user, explicit requests
//! only. A manifest match alone cannot authorize or start a service.
use super::{bound_process, field, invalid, strings, Engine, Error, Register};

fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("local startService requires {reason}"))
}

pub(super) fn request(e: &mut Engine, args: &[Register]) -> Result<u64, Error> {
    use Register::{Reference, Word};
    const STRING: &str = "Ljava/lang/String;";
    const COMPONENT: &str = "android/content/ComponentName";
    let &[Reference(_), Reference(thread), Reference(intent), Reference(0), Word(1), Reference(package), Reference(0), Word(user)] =
        args
    else {
        return Err(unsupported(
            "a foreground request without type or attribution tag",
        ));
    };
    let (caller, app) = bound_process(e)?;
    if Some(&caller) != e.local_broadcast_registry().map(super::Registry::process)
        || thread != caller.thread
        || user != caller.uid / 100_000
        || strings::contents(e, package)? != caller.package
    {
        return Err(invalid());
    }
    let component = field(
        e,
        intent,
        "android/content/Intent",
        "mComponent",
        "Landroid/content/ComponentName;",
    )?;
    let owner = field(e, component, COMPONENT, "mPackage", STRING)?;
    if strings::contents(e, owner)? != caller.package {
        return Err(unsupported("the bound package"));
    }
    let name = field(e, component, COMPONENT, "mClass", STRING)?;
    let class = String::from_utf16(&strings::contents(e, name)?).map_err(|_| invalid())?;
    let Some((_info, entry)) = e.resolve_local_service(app, &class)? else {
        return Err(unsupported("unresolved service handling"));
    };
    let process = field(
        e,
        app,
        "android/content/pm/ApplicationInfo",
        "processName",
        STRING,
    )?;
    if !strings::contents(e, process)?
        .iter()
        .copied()
        .eq(entry.process.encode_utf16())
        || !caller
            .package
            .iter()
            .copied()
            .eq(entry.process.encode_utf16())
        || entry.permission.is_some()
        || entry.isolated_process
        || entry.external_service
        || entry.single_user
        || entry.use_app_zygote
        || entry.allow_shared_isolated_process
    {
        return Err(unsupported(
            "an ordinary same-process service without a component permission",
        ));
    }
    Err(Error::DeviceProfile(format!(
        "missing guest service launch policy for {class}"
    )))
}
