//! Android 16 Context.java:5949, SystemServiceRegistry.java:855–862,
//! UserManager.java:105–119,2643–2648,6907–6929.
use super::{activity, impl_query, Engine, Error, MemberReference, Returned};
use crate::java::{
    bootstrap,
    constructors::{assign, class_value::construct},
    values::Value,
};

const OWNER: &str = "android/os/UserManager";
const NAME: &str = "user";
const BASE: &str = "Landroid/content/Context;";

impl Engine {
    /// Bind the guest user service fetcher to a configured context cache slot.
    /// This does not install a Binder or supply user data.
    pub fn bind_user_manager_service(&mut self, slot: i32) -> Result<(), Error> {
        self.bind_cached_service_factory(NAME, slot, create)
    }
}

fn create(e: &mut Engine, ctx: u64) -> Result<u64, Error> {
    let name = e.intern_utf16_string(&NAME.encode_utf16().collect::<Vec<_>>())?;
    let binder = e.service_manager_get_service(name)?;
    if binder == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "ServiceManager.getServiceOrThrow(user)".into(),
        ));
    }
    let service = e.cached_aidl_interface(
        binder,
        "android/os/IUserManager",
        "android/os/IUserManager$Stub",
        "android/os/IUserManager$Stub$Proxy",
    )?;
    construct(e, &[OWNER], |e, id, owner| {
        let ipc = e.new_user_manager_cache()?;
        assign(
            e,
            id,
            owner,
            "mIpcDataCache",
            "Ljava/lang/Object;",
            Value::Reference(ipc),
        )?;
        let profile = bootstrap::new_user_profile_cache(e, id)?;
        assign(
            e,
            id,
            owner,
            "mProfileTypeCache",
            "Landroid/app/PropertyInvalidatedCache;",
            Value::Reference(profile),
        )?;
        assign(
            e,
            id,
            owner,
            "mService",
            "Landroid/os/IUserManager;",
            Value::Reference(service),
        )?;
        let target = MemberReference {
            owner: BASE.into(),
            name: "getApplicationContext".into(),
            descriptor: "()Landroid/content/Context;".into(),
        };
        let Returned::Reference(app) = impl_query(e, ctx, &target, &[])? else {
            return Err(Error::InvalidJavaObject(
                "invalid application context".into(),
            ));
        };
        assign(
            e,
            id,
            owner,
            "mContext",
            BASE,
            Value::Reference(if app == 0 { ctx } else { app }),
        )?;
        let user = activity::user_id(e, ctx)?;
        assign(e, id, owner, "mUserId", "I", Value::Int(user as i32))
    })
}

#[cfg(test)]
mod tests {
    use super::super::{cached_service, Register};
    use super::*;

    fn fixture() -> (Engine, u64, u64, u64) {
        let (mut e, at, other, pkg, ctx, app) = bootstrap::process_name::bound_context();
        e.attach_application_context(app, ctx).unwrap();
        e.publish_primary_application(at, pkg, ctx, app).unwrap();
        e.configure_ipc_cache_flags(crate::IpcCacheFlags {
            application_shared_memory_enabled: Some(true),
            pic_uses_shared_memory: Some(true),
            pic_isolate_cache_by_uid: Some(true),
            pic_isolated_cache_statistics: Some(true),
        })
        .unwrap();
        e.bind_user_manager_service(0).unwrap();
        (e, ctx, other, app)
    }
    fn lookup(e: &mut Engine, ctx: u64) -> Result<u64, Error> {
        let key = e.new_string(NAME)?;
        cached_service(e, ctx, &[Register::Reference(key)])
    }
    fn install(e: &mut Engine) -> u64 {
        let key = e.new_string(NAME).unwrap();
        let desc = e.new_string("android.os.IUserManager").unwrap();
        let binder = e.new_local_binder(desc).unwrap();
        e.init_binder_service_cache(&[(key, binder)]).unwrap();
        binder
    }
    fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let obj = &e.java_instances.values[&id];
        let Value::Reference(r) = obj.fields[&(obj.class.clone(), name.into(), ty.into())] else {
            panic!()
        };
        assert_ne!(r, 0);
        r
    }
    #[test]
    fn manager_is_per_context_and_retains_the_application_and_actual_binder() {
        let (mut e, ctx, other, app) = fixture();
        let binder = install(&mut e);
        let first = lookup(&mut e, ctx).unwrap();
        assert_eq!(lookup(&mut e, ctx).unwrap(), first);
        // The second ContextImpl represents a secondary user in the same process.
        let Value::Reference(handles) = e.java_methods.classes["android/os/UserHandle"].fields[&(
            "CACHED_USER_HANDLES".into(),
            "[Landroid/os/UserHandle;".into(),
        )] else {
            panic!()
        };
        let secondary = crate::java::arrays::get_reference(&e, handles, 0).unwrap();
        assign(
            &mut e,
            other,
            "android/app/ContextImpl",
            "mUser",
            "Landroid/os/UserHandle;",
            Value::Reference(secondary),
        )
        .unwrap();
        let second = lookup(&mut e, other).unwrap();
        assert_ne!(first, second);
        for (id, context, user) in [(first, app, 0), (second, other, 10)] {
            assert_eq!(reference(&e, id, "mContext", BASE), context);
            assert_eq!(
                e.java_instances.values[&id].fields[&(OWNER.into(), "mUserId".into(), "I".into())],
                Value::Int(user)
            );
            let service = reference(&e, id, "mService", "Landroid/os/IUserManager;");
            assert_eq!(
                reference(&e, service, "mRemote", "Landroid/os/IBinder;"),
                binder
            );
        }
        for (field, ty) in [
            ("mIpcDataCache", "Ljava/lang/Object;"),
            (
                "mProfileTypeCache",
                "Landroid/app/PropertyInvalidatedCache;",
            ),
        ] {
            assert_ne!(
                reference(&e, first, field, ty),
                reference(&e, second, field, ty)
            );
        }
    }
    #[test]
    fn missing_binder_does_not_publish_and_retry_uses_the_new_entry() {
        let (mut e, ctx, _, _) = fixture();
        assert!(e.bind_user_manager_service(1).is_err());
        assert!(matches!(
            lookup(&mut e, ctx),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(!e.java_instances.values.values().any(|v| v.class == OWNER));
        install(&mut e);
        assert_ne!(lookup(&mut e, ctx).unwrap(), 0);
    }
}
