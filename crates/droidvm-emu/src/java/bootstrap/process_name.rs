//! Application.java:335 and ActivityThread.java:961–970,2940–2944.
//! Reading the global slot does not publish a detached thread.
use crate::java::fields::{self, Operand};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
const THREAD: &str = "android/app/ActivityThread";
const THREAD_T: &str = "Landroid/app/ActivityThread;";
const DATA: &str = "android/app/ActivityThread$AppBindData";
const DATA_T: &str = "Landroid/app/ActivityThread$AppBindData;";
const STRING: &str = "Ljava/lang/String;";

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    let name = match owner {
        "android/app/Application" => "getProcessName",
        THREAD => "currentProcessName",
        _ => return None,
    };
    Some(Method {
        name: name.into(),
        descriptor: "()Ljava/lang/String;".into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if !definition(owner).is_some_and(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected process name declaration".into(),
        ));
    }
    Ok(true)
}

fn member(owner: &str, name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}
fn reference(e: &mut Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match fields::read_instance(e, THREAD, &member(owner, name, ty), 2, id)? {
        Operand::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}
fn thread(e: &mut Engine) -> Result<u64, Error> {
    match fields::read(
        e,
        THREAD,
        &member(THREAD, "sCurrentActivityThread", THREAD_T),
        2,
    )? {
        Operand::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaField("sCurrentActivityThread".into())),
    }
}

pub(in crate::java) fn current(e: &mut Engine) -> Result<u64, Error> {
    let owner = thread(e)?;
    if owner == 0 {
        return Ok(0);
    }
    let data = reference(e, owner, THREAD, "mBoundApplication", DATA_T)?;
    if data == 0 {
        return Ok(0);
    }
    reference(e, data, DATA, "processName", STRING)
}

// Offline snapshot of the fields visible after handleBindApplication selects
// LoadedApk. This does not simulate Binder delivery, providers or instrumentation.
#[cfg(test)]
#[allow(dead_code)]
pub(in crate::java) fn bind_primary_fixture(
    e: &mut Engine,
    at: u64,
    loader: u64,
) -> Result<u64, Error> {
    use crate::java::{
        constructors::{assign, class_value::construct},
        values::Value,
    };
    const INFO: &str = "Landroid/content/pm/ApplicationInfo;";
    const PKG: &str = "Landroid/app/LoadedApk;";
    let main = e.main_looper()?;
    if main == 0
        || main != e.my_looper()?
        || thread(e)? != 0
        || reference(e, at, THREAD, "mLooper", "Landroid/os/Looper;")? != main
        || reference(e, at, THREAD, "mBoundApplication", DATA_T)? != 0
    {
        return Err(Error::InvalidJavaObject(
            "expected detached main ActivityThread".into(),
        ));
    }
    let info = e.new_primary_application_info(loader)?;
    let name = reference(
        e,
        info,
        "android/content/pm/ApplicationInfo",
        "processName",
        STRING,
    )?;
    if name == 0 || crate::strings::contents(e, name)?.is_empty() {
        return Err(Error::InvalidJavaObject(
            "missing primary process name".into(),
        ));
    }
    let pkg = e.primary_package_for_thread(loader, info, at)?;
    let data = construct(e, &[DATA], |_, _, _| Ok(()))?;
    for (field, ty, value) in [
        ("processName", STRING, name),
        ("appInfo", INFO, info),
        ("info", PKG, pkg),
    ] {
        assign(e, data, DATA, field, ty, Value::Reference(value))?;
    }
    fields::write_instance(
        e,
        THREAD,
        "handleBindApplication",
        &member(THREAD, "mBoundApplication", DATA_T),
        2,
        at,
        Operand::Reference(data),
    )?;
    fields::write(
        e,
        THREAD,
        "attach",
        &member(THREAD, "sCurrentActivityThread", THREAD_T),
        2,
        Operand::Reference(at),
    )?;
    Ok(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::constructors::{assign, class_value::construct};
    #[test]
    fn process_name_uses_bound_record_and_not_the_package_name() {
        let (mut e, at, _, _, _, _) = crate::java::application::context_fixture();
        assert_eq!(current(&mut e).unwrap(), 0);
        let field = member(THREAD, "sCurrentActivityThread", THREAD_T);
        fields::write(&mut e, THREAD, "attach", &field, 2, Operand::Reference(at)).unwrap();
        assert_eq!(current(&mut e).unwrap(), 0);
        let data = construct(&mut e, &[DATA], |_, _, _| Ok(())).unwrap();
        let name = e.new_string("example.app:worker").unwrap();
        assign(
            &mut e,
            data,
            DATA,
            "processName",
            STRING,
            crate::java::values::Value::Reference(name),
        )
        .unwrap();
        fields::write_instance(
            &mut e,
            THREAD,
            "handleBindApplication",
            &member(THREAD, "mBoundApplication", DATA_T),
            2,
            at,
            Operand::Reference(data),
        )
        .unwrap();
        assert_eq!(current(&mut e).unwrap(), name);
        e.current_tid += 1;
        assert_eq!(current(&mut e).unwrap(), name);
    }
}
