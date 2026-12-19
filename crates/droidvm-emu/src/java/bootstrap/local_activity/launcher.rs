//! Android 16 ILauncherApps.aidl and LauncherAppsService.java:319–335.
//! A VM-private local interface attached to a distinct guest Binder. Its
//! registration path runs synchronously without a driver or a Parcel.
use super::{
    binder, construct, field, local_binder, process, strings, Engine, Error, StickyActions,
};
use crate::broadcast::registry::launcher::Subscriptions;

const OWNER: &str = "org/droidvm/internal/LocalLauncherApps";
const DESCRIPTOR: &str = "android.content.pm.ILauncherApps";
const CALLBACK: &str = "android/content/pm/LauncherApps$1";

#[derive(Clone, Debug)]
pub(super) struct Service {
    binder: u64,
    subscriptions: Subscriptions,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid local launcher service binding".into())
}

fn create(e: &mut Engine) -> Result<(u64, u64), Error> {
    let mut holder = None;
    let result = construct(e, &[binder::OWNER, OWNER], |e, id, owner| {
        if owner == binder::OWNER {
            holder = Some((id, binder::init_holder(e, id, 0)?));
            Ok(())
        } else {
            binder::attach_local(e, id, DESCRIPTOR)
        }
    });
    if let Err(error) = result {
        if let Some((id, token)) = holder {
            e.release_local_binder_holder(id, token)?;
        }
        return Err(error);
    }
    holder.ok_or_else(invalid)
}

impl Engine {
    /// Install the local activity and launcher services together in a fresh
    /// process cache. Both registries start with no receivers or listeners.
    pub fn install_local_broadcast_and_launcher_services(
        &mut self,
        require_explicit: bool,
        sticky: StickyActions,
        others: &[(u64, u64)],
        restart_query_disabled: bool,
    ) -> Result<u64, Error> {
        if self.java_methods.local_activity.is_some() || crate::jni::pending(self).is_some() {
            return Err(invalid());
        }
        let archive = self.java_methods.archive.as_ref().ok_or_else(invalid)?;
        if archive.find_class(&format!("L{OWNER};"))?.is_some() {
            return Err(Error::DeviceProfile(
                "local launcher service class collision".into(),
            ));
        }
        let name = self.intern_utf16_string(&"launcherapps".encode_utf16().collect::<Vec<_>>())?;
        let (id, token) = create(self)?;
        let mut entries = others.to_vec();
        entries.push((name, id));
        let install = local_binder(self, id, DESCRIPTOR).and_then(|()| {
            self.install_local_broadcast_service_with_binders(require_explicit, sticky, &entries)
        });
        let activity = match install {
            Ok(v) => v,
            Err(err) => {
                self.release_local_binder_holder(id, token)?;
                self.java_instances.discard_unpublished(id);
                return Err(err);
            }
        };
        self.java_methods
            .local_activity
            .as_mut()
            .ok_or_else(invalid)?
            .launcher = Some(Service {
            binder: id,
            subscriptions: Subscriptions::new(restart_query_disabled),
        });
        Ok(activity)
    }

    pub fn local_launcher_subscriptions(&self) -> Option<&Subscriptions> {
        Some(
            &self
                .java_methods
                .local_activity
                .as_ref()?
                .launcher
                .as_ref()?
                .subscriptions,
        )
    }
}

pub(in crate::java::bootstrap) fn subscribe(
    e: &mut Engine,
    service: u64,
    launcher: u64,
    name: u64,
    listener: u64,
) -> Result<(), Error> {
    if e.java_methods
        .local_activity
        .as_ref()
        .and_then(|a| a.launcher.as_ref())
        .is_none_or(|s| s.binder != service)
    {
        return Err(Error::JavaLinkingUnavailable(
            "ILauncherApps.addOnAppsChangedListener requires a guest service transaction".into(),
        ));
    }
    local_binder(e, service, DESCRIPTOR)?;
    let caller = process(e)?;
    let package = strings::contents(e, name)?;
    local_binder(e, listener, "android.content.pm.IOnAppsChangedListener")?;
    if e.java_instances
        .values
        .get(&listener)
        .is_none_or(|v| v.class != CALLBACK)
        || field(
            e,
            listener,
            CALLBACK,
            "this$0",
            "Landroid/content/pm/LauncherApps;",
        )? != launcher
    {
        return Err(invalid());
    }
    // No Java call or scheduling point while the listener map is borrowed.
    let local = e.java_methods.local_activity.as_mut().ok_or_else(invalid)?;
    local
        .launcher
        .as_mut()
        .ok_or_else(invalid)?
        .subscriptions
        .register(&local.registry, &caller, package, listener)
}

#[test]
fn launcher_binder_exposes_the_attached_owner_only_while_live() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let (id, token) = create(&mut e).unwrap();
    let key = e.new_string("launcherapps").unwrap();
    e.init_binder_service_cache(&[(key, id)]).unwrap();
    let cached = e.service_manager_get_service(key).unwrap();
    assert_eq!(cached, id);
    local_binder(&e, id, DESCRIPTOR).unwrap();
    assert!(local_binder(&e, id, "android.app.IActivityManager").is_err());
    let service = e
        .cached_aidl_interface(
            cached,
            "android/content/pm/ILauncherApps",
            "android/content/pm/ILauncherApps$Stub",
            "android/content/pm/ILauncherApps$Stub$Proxy",
        )
        .unwrap();
    assert_eq!(service, id);
    assert!(subscribe(&mut e, id, 0, key, 0).is_err());
    e.release_local_binder_holder(id, token).unwrap();
    assert!(local_binder(&e, id, DESCRIPTOR).is_err());
    assert!(e.service_manager_get_service(key).is_err());
}
