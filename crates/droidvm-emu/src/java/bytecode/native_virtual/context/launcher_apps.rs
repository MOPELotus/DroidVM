//! Android 16 SystemServiceRegistry.java:880–885, LauncherApps.java:194–204,
//! 677–689,2038. The service constructor never registers an app callback.
use super::{cached_service, packages, Engine, Error, Register, Returned};
use crate::java::{
    bootstrap::{launcher_listener, new_default},
    constructors::{assign, class_value::construct_on},
    instances,
    values::Value,
};

const OWNER: &str = "android/content/pm/LauncherApps";
const NAME: &str = "launcherapps";

impl Engine {
    /// Bind an observed launcher service slot without preloading a Binder.
    pub fn bind_launcher_apps_service(&mut self, slot: i32) -> Result<(), Error> {
        self.bind_cached_service_factory(NAME, slot, create)
    }
}

fn create(e: &mut Engine, context: u64) -> Result<u64, Error> {
    let id = instances::allocate(e, OWNER, "Landroid/content/pm/LauncherApps;")?;
    let mut listener = None;
    let result = (|| {
        let key = e.intern_utf16_string(&NAME.encode_utf16().collect::<Vec<_>>())?;
        let binder = e.service_manager_get_service(key)?;
        let service = e.cached_aidl_interface(
            binder,
            "android/content/pm/ILauncherApps",
            "android/content/pm/ILauncherApps$Stub",
            "android/content/pm/ILauncherApps$Stub$Proxy",
        )?;
        construct_on(e, &[OWNER], Some(id), |e, id, _| {
            let put = |e: &mut Engine, name: &str, ty: &str, value| {
                assign(e, id, OWNER, name, ty, Value::Reference(value))
            };
            for name in ["mCallbacks", "mDelegates"] {
                let list = new_default(e, OWNER, "Ljava/util/ArrayList;")?;
                put(e, name, "Ljava/util/List;", list)?;
            }
            let callbacks = new_default(e, OWNER, "Ljava/util/HashMap;")?;
            put(e, "mShortcutChangeCallbacks", "Ljava/util/Map;", callbacks)?;
            let callback = launcher_listener::new(e, id)?;
            listener = Some(callback);
            put(
                e,
                "mAppsChangedListener",
                "Landroid/content/pm/IOnAppsChangedListener$Stub;",
                callback,
            )?;
            put(e, "mContext", "Landroid/content/Context;", context)?;
            put(e, "mService", "Landroid/content/pm/ILauncherApps;", service)?;
            let Returned::Reference(pm) = packages::manager(e, context)? else {
                return Err(Error::InvalidJavaObject("invalid package manager".into()));
            };
            put(e, "mPm", "Landroid/content/pm/PackageManager;", pm)?;
            // Context.java:4625–4628, SystemServiceRegistry.java:855–862.
            let user = e.intern_utf16_string(&"user".encode_utf16().collect::<Vec<_>>())?;
            let manager = cached_service(e, context, &[Register::Reference(user)])?;
            if manager != 0
                && !crate::java::assignability::reference(e, manager, "Landroid/os/UserManager;")?
            {
                return Err(Error::InvalidJavaObject("invalid user manager".into()));
            }
            put(e, "mUserManager", "Landroid/os/UserManager;", manager)
        })
    })();
    if result.is_err() {
        if let Some(callback) = listener {
            launcher_listener::discard(e, callback)?;
        }
        e.java_instances.discard_unpublished(id);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::application::context_fixture;
    #[test]
    fn missing_user_binding_retries_without_publishing_a_partial_launcher() {
        let (mut e, _, _, _, _, ctx) = context_fixture();
        e.bind_launcher_apps_service(0).unwrap();
        assert!(e.bind_launcher_apps_service(1).is_err());
        let key = e.new_string(NAME).unwrap();
        let descriptor = e.new_string("android.content.pm.ILauncherApps").unwrap();
        let binder = e.new_local_binder(descriptor).unwrap();
        e.init_binder_service_cache(&[(key, binder)]).unwrap();
        for _ in 0..2 {
            let result = cached_service(&mut e, ctx, &[Register::Reference(key)]);
            assert!(
                matches!(&result,Err(Error::JavaLinkingUnavailable(reason)) if reason=="missing Context.USER_SERVICE cache binding"),
                "{result:?}"
            );
            assert!(!e
                .java_instances
                .values
                .values()
                .any(|v| v.class == OWNER || v.class == "android/content/pm/LauncherApps$1"));
        }
    }
}
