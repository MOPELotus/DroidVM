//! A VM-private local Binder for an explicitly requested, uncached broadcast
//! registry. It never connects to a driver or loads code from another APK.
mod app_ops;
mod battery;
mod bring;
pub(super) mod launcher;
mod policy;
mod registration;
mod start;
mod stats;
mod statsd;
use super::{binder, process_name};
use crate::broadcast::registry::{Process, Registry, StickyActions};
use crate::java::{
    bytecode::Register,
    constructors::class_value::construct,
    instances::Construction,
    linking::{virtual_method, Dispatch},
    native_methods::{REGISTER_WITH_FEATURE, START_SERVICE},
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(in crate::java) const OWNER: &str = "org/droidvm/internal/LocalActivityManager";
const DESCRIPTOR: &str = "android.app.IActivityManager";

#[derive(Clone, Debug)]
pub(in crate::java) struct Service {
    binder: u64,
    registry: Registry,
    launcher: Option<launcher::Service>,
    policy: Option<crate::service_start::StartPolicy>,
    pending: Option<crate::service_start::PendingStart>,
    battery_running: Option<crate::service_start::RunningBatteryService>,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid local activity service binding".into())
}

fn field(e: &Engine, id: u64, class: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let o = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    match o.fields.get(&(class.into(), name.into(), ty.into())) {
        Some(&Value::Reference(value)) if value != 0 => Ok(value),
        _ => Err(invalid()),
    }
}

fn local_binder(e: &Engine, id: u64, descriptor: &str) -> Result<(), Error> {
    e.check_local_binder(id)?;
    let name = field(e, id, binder::OWNER, "mDescriptor", "Ljava/lang/String;")?;
    if !strings::contents(e, name)?
        .iter()
        .copied()
        .eq(descriptor.encode_utf16())
        || field(e, id, binder::OWNER, "mOwner", "Landroid/os/IInterface;")? != id
    {
        return Err(invalid());
    }
    Ok(())
}

// BroadcastController.java:299–332,1930–1937. Recheck the bound application
// token, package, UID and published application on every local request.
fn process(e: &mut Engine) -> Result<Process, Error> {
    bound_process(e).map(|(caller, _)| caller)
}

pub(super) fn bound_process(e: &mut Engine) -> Result<(Process, u64), Error> {
    const AT: &str = "android/app/ActivityThread";
    const DATA: &str = "android/app/ActivityThread$AppBindData";
    const PKG: &str = "android/app/LoadedApk";
    const INFO: &str = "android/content/pm/ApplicationInfo";
    let uid = e.application_uid.ok_or_else(invalid)?;
    let at = process_name::thread(e)?;
    let thread = field(
        e,
        at,
        AT,
        "mAppThread",
        "Landroid/app/ActivityThread$ApplicationThread;",
    )?;
    local_binder(e, thread, "android.app.IApplicationThread")?;
    let data = field(
        e,
        at,
        AT,
        "mBoundApplication",
        "Landroid/app/ActivityThread$AppBindData;",
    )?;
    let pkg = field(e, data, DATA, "info", "Landroid/app/LoadedApk;")?;
    let app = field(e, pkg, PKG, "mApplication", "Landroid/app/Application;")?;
    if app != process_name::current_application(e)?
        || field(
            e,
            pkg,
            PKG,
            "mActivityThread",
            "Landroid/app/ActivityThread;",
        )? != at
    {
        return Err(invalid());
    }
    let info = field(
        e,
        data,
        DATA,
        "appInfo",
        "Landroid/content/pm/ApplicationInfo;",
    )?;
    if field(
        e,
        pkg,
        PKG,
        "mApplicationInfo",
        "Landroid/content/pm/ApplicationInfo;",
    )? != info
    {
        return Err(invalid());
    }
    let integer = |name: &str| match e.java_instances.values[&info].fields.get(&(
        INFO.into(),
        name.into(),
        "I".into(),
    )) {
        Some(&Value::Int(v)) => Ok(v as u32),
        _ => Err(invalid()),
    };
    // ApplicationInfo.java:567,2629–2631.
    if integer("uid")? != uid || integer("privateFlags")? & (1 << 7) != 0 {
        return Err(invalid());
    }
    let package = strings::contents(e, field(e, pkg, PKG, "mPackageName", "Ljava/lang/String;")?)?;
    let prefix = e
        .java_methods
        .app_prefix
        .as_deref()
        .and_then(|v| v.strip_suffix('/'))
        .ok_or_else(invalid)?;
    if !package
        .iter()
        .copied()
        .eq(prefix.replace('/', ".").encode_utf16())
    {
        return Err(invalid());
    }
    Ok((
        Process {
            uid,
            pid: e.process_id,
            thread,
            package,
        },
        info,
    ))
}

impl Engine {
    /// Install a single-user, uncached registry on a fresh service cache.
    /// Both sticky action sets and compatibility change 161145287 are
    /// caller-supplied. This service never delivers or starts components.
    pub fn install_local_broadcast_service(
        &mut self,
        require_explicit: bool,
        sticky: StickyActions,
    ) -> Result<u64, Error> {
        self.install_local_broadcast_service_with_binders(require_explicit, sticky, &[])
    }

    /// Publish the activity service and the other process startup Binders in
    /// one `ServiceManager` cache initialization. No other interface is attached.
    pub fn install_local_broadcast_service_with_binders(
        &mut self,
        require_explicit: bool,
        sticky: StickyActions,
        others: &[(u64, u64)],
    ) -> Result<u64, Error> {
        if self.java_methods.local_activity.is_some() || crate::jni::pending(self).is_some() {
            return Err(invalid());
        }
        let archive = self.java_methods.archive.as_ref().ok_or_else(invalid)?;
        if archive.find_class(&format!("L{OWNER};"))?.is_some() {
            return Err(Error::DeviceProfile(
                "local activity service class collision".into(),
            ));
        }
        let registry =
            Registry::new(process(self)?, require_explicit, sticky).map_err(|_| invalid())?;
        let name = self.intern_utf16_string(&"activity".encode_utf16().collect::<Vec<_>>())?;
        let mut holder = None;
        let result = construct(self, &[binder::OWNER, OWNER], |e, id, c| {
            if c == binder::OWNER {
                holder = Some((id, binder::init_holder(e, id, 0)?));
                Ok(())
            } else {
                binder::attach_local(e, id, DESCRIPTOR)
            }
        })
        .and_then(|id| {
            local_binder(self, id, DESCRIPTOR)?;
            let mut entries = vec![(name, id)];
            entries.extend_from_slice(others);
            self.init_binder_service_cache(&entries)?;
            Ok(id)
        });
        match result {
            Ok(id) => {
                self.java_methods.local_activity = Some(Service {
                    binder: id,
                    registry,
                    launcher: None,
                    policy: None,
                    pending: None,
                    battery_running: None,
                });
                Ok(id)
            }
            Err(error) => {
                if let Some((id, token)) = holder {
                    self.release_local_binder_holder(id, token)?;
                }
                Err(error)
            }
        }
    }

    /// Return a read-only view of this VM's registered broadcast filters.
    pub fn local_broadcast_registry(&self) -> Option<&Registry> {
        self.java_methods
            .local_activity
            .as_ref()
            .map(|v| &v.registry)
    }
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    args: &[Register],
) -> Result<Option<u64>, Error> {
    let Some(service) = e.java_methods.local_activity.as_ref() else {
        return Ok(None);
    };
    let id = service.binder;
    if args.first() != Some(&Register::Reference(id)) {
        return Ok(None);
    }
    local_binder(e, id, DESCRIPTOR)?;
    let launch = target.name == "startService" && target.descriptor == START_SERVICE;
    if !launch
        && (target.name != "registerReceiverWithFeature"
            || target.descriptor != REGISTER_WITH_FEATURE)
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "local activity service does not implement {}",
            target.name
        )));
    }
    let (owner, index) = virtual_method(
        e,
        "android/app/ContextImpl",
        target,
        id,
        Dispatch::Interface,
    )?;
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    if owner != OWNER
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    if launch {
        start::request(e, args).map(Some)
    } else {
        registration::register(e, args).map(Some)
    }
}
