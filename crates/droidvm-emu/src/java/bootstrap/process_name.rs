//! Application.java:335 and ActivityThread.java:961–970,2940–2944.
//! Reading the global slot does not publish a detached thread.
mod publication;
use crate::java::fields::{self, Operand};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
#[cfg(test)]
pub(in crate::java) use publication::bound_context;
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
pub(super) fn thread(e: &mut Engine) -> Result<u64, Error> {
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

// ActivityThread.java:2912–2914,3232–3234.
pub(super) fn current_application(e: &mut Engine) -> Result<u64, Error> {
    let at = thread(e)?;
    if at == 0 {
        return Ok(0);
    }
    reference(
        e,
        at,
        THREAD,
        "mInitialApplication",
        "Landroid/app/Application;",
    )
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

const INFO: &str = "Landroid/content/pm/ApplicationInfo;";
const PKG: &str = "Landroid/app/LoadedApk;";

fn check_main(e: &mut Engine, at: u64) -> Result<(), Error> {
    use crate::java::instances::Construction;
    let main = e.main_looper()?;
    if main == 0
        || main != e.my_looper()?
        || !e
            .java_instances
            .values
            .get(&at)
            .is_some_and(|obj| obj.class == THREAD && obj.construction == Construction::Complete)
        || reference(e, at, THREAD, "mLooper", "Landroid/os/Looper;")? != main
        || reference(e, at, THREAD, "mBoundApplication", DATA_T)? != 0
    {
        return Err(Error::InvalidJavaObject(
            "expected unbound main ActivityThread".into(),
        ));
    }
    Ok(())
}

impl Engine {
    /// Publish the main thread as in Android 16 `ActivityThread.java:8730–8731`.
    /// This models local attachment only, without an activity manager connection.
    pub fn attach_activity_thread(&mut self, at: u64) -> Result<(), Error> {
        check_main(self, at)?;
        if thread(self)? != 0 {
            return Err(Error::InvalidJavaObject(
                "ActivityThread already attached".into(),
            ));
        }
        fields::write(
            self,
            THREAD,
            "attach",
            &member(THREAD, "sCurrentActivityThread", THREAD_T),
            2,
            Operand::Reference(at),
        )
    }

    /// Bind the default process to a single installed APK and return its `LoadedApk`.
    /// A failure after `mBoundApplication` is published preserves guest state and
    /// cannot be retried. Application construction and `onCreate` are separate.
    pub fn bind_primary_application(&mut self, at: u64, loader: u64) -> Result<u64, Error> {
        check_main(self, at)?;
        if thread(self)? != at {
            return Err(Error::InvalidJavaObject(
                "expected attached ActivityThread".into(),
            ));
        }
        let info = self.new_primary_application_info(loader)?;
        let pkg = bind_package(self, at, info)?;
        self.install_primary_loader(pkg, loader, info)?;
        Ok(pkg)
    }
}

// Android 16 ActivityThread.java:1376–1378,7542,7635–7637. Publish the
// process name before package creation, then data.info before guest factory code.
fn bind_package(e: &mut Engine, at: u64, info: u64) -> Result<u64, Error> {
    use crate::java::constructors::class_value::construct;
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
    let data = construct(e, &[DATA], |_, _, _| Ok(()))?;
    let write = |vm: &mut Engine, field, ty, value| {
        fields::write_instance(
            vm,
            THREAD,
            "handleBindApplication",
            &member(DATA, field, ty),
            2,
            data,
            Operand::Reference(value),
        )
    };
    write(e, "processName", STRING, name)?;
    write(e, "appInfo", INFO, info)?;
    fields::write_instance(
        e,
        THREAD,
        "handleBindApplication",
        &member(THREAD, "mBoundApplication", DATA_T),
        2,
        at,
        Operand::Reference(data),
    )?;
    let pkg = e.code_package(info, at)?;
    write(e, "info", PKG, pkg)?;
    Ok(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::constructors::assign;

    #[test]
    fn main_thread_attachment_is_unique_and_loader_failure_does_not_bind() {
        let (mut e, at, pkg, _, _, _) = crate::java::application::context_fixture();
        assert!(e.bind_primary_application(at, 0).is_err());
        assert!(e.attach_activity_thread(0).is_err());
        assert!(e.attach_activity_thread(pkg).is_err());
        e.current_tid += 1;
        assert!(e.attach_activity_thread(at).is_err());
        e.current_tid -= 1;
        assert_eq!(thread(&mut e).unwrap(), 0);
        e.attach_activity_thread(at).unwrap();
        let second = e.new_detached_activity_thread().unwrap();
        assert!(e.attach_activity_thread(at).is_err());
        assert!(e.attach_activity_thread(second).is_err());
        assert!(matches!(
            e.bind_primary_application(second, 0),
            Err(Error::InvalidJavaObject(_))
        ));
        assert!(e.bind_primary_application(at, 0).is_err());
        assert_eq!(thread(&mut e).unwrap(), at);
        assert_eq!(
            reference(&mut e, at, THREAD, "mBoundApplication", DATA_T).unwrap(),
            0
        );
        assert_eq!(current(&mut e).unwrap(), 0);
    }

    #[test]
    fn package_failure_preserves_bound_record_and_prevents_retry() {
        let (mut e, at, _, name, _, _) = crate::java::application::context_fixture();
        e.attach_activity_thread(at).unwrap();
        let info = crate::java::bootstrap::new_default(&mut e, THREAD, INFO).unwrap();
        assert!(bind_package(&mut e, at, info).is_err());
        assert_eq!(
            reference(&mut e, at, THREAD, "mBoundApplication", DATA_T).unwrap(),
            0
        );
        let secondary = e.new_string("x86").unwrap();
        for (field, value) in [("processName", name), ("secondaryCpuAbi", secondary)] {
            assign(
                &mut e,
                info,
                "android/content/pm/ApplicationInfo",
                field,
                STRING,
                crate::java::values::Value::Reference(value),
            )
            .unwrap();
        }
        assert!(matches!(
            bind_package(&mut e, at, info),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(current(&mut e).unwrap(), name);
        let data = reference(&mut e, at, THREAD, "mBoundApplication", DATA_T).unwrap();
        assert_eq!(reference(&mut e, data, DATA, "info", PKG).unwrap(), 0);
        assert!(matches!(
            e.bind_primary_application(at, 0),
            Err(Error::InvalidJavaObject(_))
        ));
        assert_eq!(current(&mut e).unwrap(), name);
    }

    #[test]
    fn process_name_uses_bound_record_and_not_the_package_name() {
        let (mut e, at, _, _, _, _) = crate::java::application::context_fixture();
        assert_eq!(current(&mut e).unwrap(), 0);
        e.attach_activity_thread(at).unwrap();
        assert_eq!(current(&mut e).unwrap(), 0);
        let info = crate::java::bootstrap::new_default(&mut e, THREAD, INFO).unwrap();
        let name = e.new_string("example.app:worker").unwrap();
        assign(
            &mut e,
            info,
            "android/content/pm/ApplicationInfo",
            "processName",
            STRING,
            crate::java::values::Value::Reference(name),
        )
        .unwrap();
        let pkg = bind_package(&mut e, at, info).unwrap();
        let data = reference(&mut e, at, THREAD, "mBoundApplication", DATA_T).unwrap();
        assert_eq!(
            reference(&mut e, data, DATA, "appInfo", INFO).unwrap(),
            info
        );
        assert_eq!(reference(&mut e, data, DATA, "info", PKG).unwrap(), pkg);
        assert_eq!(
            e.java_instances.values[&pkg].fields[&(
                "android/app/LoadedApk".into(),
                "mActivityThread".into(),
                THREAD_T.into()
            )],
            crate::java::values::Value::Reference(at)
        );
        assert!(e.bind_primary_application(at, 0).is_err());
        assert!(e.attach_activity_thread(at).is_err());
        assert_eq!(current(&mut e).unwrap(), name);
        e.current_tid += 1;
        assert_eq!(current(&mut e).unwrap(), name);
    }
}
