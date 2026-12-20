//! Caller-supplied observations for ActivityManager.getRunningAppProcesses.
use super::{new_default, Engine, Error, OWNER};
use crate::java::{
    array_list,
    bytecode::{Register, Returned},
    constructors::assign,
    instances::Construction,
    values::Value,
};
use droidvm_apk::dex::Method;
const INFO: &str = "android/app/ActivityManager$RunningAppProcessInfo";
const NAME: &str = "getRunningAppProcesses";
const DESC: &str = "()Ljava/util/List;";

/// A visible process in the guest's `ActivityManager` snapshot.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunningAppProcess {
    pub process_name: String,
    pub pid: i32,
    pub uid: i32,
    pub importance: i32,
}

impl Engine {
    /// Replace the ordered guest observation. Include the current process explicitly.
    /// Previously returned Java lists and their elements are independent copies.
    pub fn configure_running_app_processes(
        &mut self,
        rows: Vec<RunningAppProcess>,
    ) -> Result<(), Error> {
        let mut pids = std::collections::HashSet::new();
        for row in &rows {
            if row.process_name.is_empty()
                || row.process_name.contains('\0')
                || row.pid <= 0
                || row.uid < 0
                || !pids.insert(row.pid)
            {
                return Err(Error::DeviceProfile(
                    "invalid running app process or duplicate pid".into(),
                ));
            }
        }
        self.properties.running_app_processes = Some(rows.into());
        Ok(())
    }
}

pub(in crate::java) fn definition(class: &str) -> Option<Method> {
    (class == OWNER).then(|| Method {
        name: NAME.into(),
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
    if class != OWNER || name != NAME || desc != DESC {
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
            "unverified ActivityManager.getRunningAppProcesses".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    if !args.is_empty()
        || !e
            .java_instances
            .values
            .get(&receiver)
            .is_some_and(|v| v.class == OWNER && v.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaMethod(
            "invalid ActivityManager.getRunningAppProcesses invocation".into(),
        ));
    }
    let rows = e
        .properties
        .running_app_processes
        .clone()
        .ok_or_else(|| Error::DeviceProfile("missing guest running app processes".into()))?;
    let list = array_list::new(e)?;
    for row in rows.iter() {
        let id = new_default(
            e,
            OWNER,
            "Landroid/app/ActivityManager$RunningAppProcessInfo;",
        )?;
        let name = e.new_utf16_string(&row.process_name.encode_utf16().collect::<Vec<_>>())?;
        assign(
            e,
            id,
            INFO,
            "processName",
            "Ljava/lang/String;",
            Value::Reference(name),
        )?;
        for (field, value) in [
            ("pid", row.pid),
            ("uid", row.uid),
            ("importance", row.importance),
        ] {
            assign(e, id, INFO, field, "I", Value::Int(value))?;
        }
        // A constructor default is not an observation of a running process.
        e.java_instances.retain_fields(id, |(owner, name, _)| {
            owner != INFO || matches!(name.as_str(), "processName" | "pid" | "uid" | "importance")
        })?;
        array_list::append(e, list, id)?;
    }
    Ok(Returned::Reference(list))
}
