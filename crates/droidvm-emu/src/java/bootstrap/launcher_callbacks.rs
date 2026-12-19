//! Android 16 LauncherApps.java:1933–1971,2007–2036,2222–2249.
use super::handler;
use crate::java::{
    array_list, assignability,
    bytecode::{Register, Returned},
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
const OWNER: &str = "android/content/pm/LauncherApps";
const CB: &str = "Landroid/content/pm/LauncherApps$Callback;";
const HANDLER: &str = "android/os/Handler";
const WRAPPER: &str = "android/content/pm/LauncherApps$CallbackMessageHandler";
const DESC: &str = "(Landroid/content/pm/LauncherApps$Callback;)V";

pub(in crate::java) fn definition(class: &str) -> Option<Method> {
    (class == OWNER).then(|| Method {
        name: "registerCallback".into(),
        descriptor: DESC.into(),
        access_flags: 1,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    class: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if class != OWNER || name != "registerCallback" || desc != DESC {
        return Ok(false);
    }
    if !e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unverified LauncherApps.registerCallback".into(),
        ));
    }
    Ok(true)
}

fn reference(e: &mut Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let key = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    let Operand::Reference(value) = fields::read_instance(e, owner, &key, 2, id)? else {
        return Err(Error::InvalidJavaField(name.into()));
    };
    Ok(value)
}

fn notify(e: &mut Engine, id: u64) -> Result<(), Error> {
    let service = reference(
        e,
        id,
        OWNER,
        "mService",
        "Landroid/content/pm/ILauncherApps;",
    )?;
    let ctx = reference(e, id, OWNER, "mContext", "Landroid/content/Context;")?;
    let pkg = reference(
        e,
        ctx,
        "android/app/ContextImpl",
        "mPackageInfo",
        "Landroid/app/LoadedApk;",
    )?;
    let _name = reference(
        e,
        pkg,
        "android/app/LoadedApk",
        "mPackageName",
        "Ljava/lang/String;",
    )?;
    let _listener = reference(
        e,
        id,
        OWNER,
        "mAppsChangedListener",
        "Landroid/content/pm/IOnAppsChangedListener$Stub;",
    )?;
    if service == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "LauncherApps null ILauncherApps service".into(),
        ));
    }
    Err(Error::JavaLinkingUnavailable(
        "ILauncherApps.addOnAppsChangedListener requires a guest service transaction".into(),
    ))
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    let callback = match args {
        [Register::Word(0)] => 0,
        [Register::Reference(value)] if *value == 0 || assignability::reference(e, *value, CB)? => {
            *value
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid LauncherApps.Callback".into(),
            ))
        }
    };
    monitor::synchronized(e, id, |e| {
        if callback == 0 {
            return Ok(Returned::Void);
        }
        let list = reference(e, id, OWNER, "mCallbacks", "Ljava/util/List;")?;
        let entries = array_list::contents(e, list)?;
        for &entry in &entries {
            if reference(e, entry, WRAPPER, "mCallback", CB)? == callback {
                return Ok(Returned::Void);
            }
        }
        // This overload delegates with a null Handler. A new synchronous Handler
        // selects the calling thread's Looper, then the wrapper uses async mode.
        let handler = e.new_thread_handler(false)?;
        let looper = reference(e, handler, HANDLER, "mLooper", "Landroid/os/Looper;")?;
        let item = construct(e, &[HANDLER, WRAPPER], |e, obj, owner| {
            if owner == HANDLER {
                handler::init_handler(e, obj, looper, true)
            } else {
                assign(e, obj, owner, "mCallback", CB, Value::Reference(callback))
            }
        })?;
        array_list::append(e, list, item)?;
        if entries.is_empty() {
            notify(e, id)?;
        }
        Ok(Returned::Void)
    })
}
