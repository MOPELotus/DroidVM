//! Android 16 ContextImpl.java:278–406,3560–3651,3835–3842.
//! The static resource binding step lives in the resources module.
mod resources;
use super::{member, reference, APP, INFO, PKG, STRING};
use crate::java::{
    arrays,
    bootstrap::new_default,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};

const OWNER: &str = "android/app/ContextImpl";
const BASE: &str = "android/content/Context";
const CONTEXT: &str = "Landroid/content/Context;";
const THREAD: &str = "android/app/ActivityThread";
const THREAD_T: &str = "Landroid/app/ActivityThread;";
const RESOLVER: &str = "android/content/ContentResolver";
const CHILD: &str = "android/app/ContextImpl$ApplicationContentResolver";
const OBJECT: &str = "Ljava/lang/Object;";
const LOCKS: [&str; 9] = [
    "mThemeLock",
    "mDatabasesDirLock",
    "mPreferencesDirLock",
    "mFilesDirLock",
    "mCratesDirLock",
    "mNoBackupFilesDirLock",
    "mCacheDirLock",
    "mCodeCacheDirLock",
    "mMiscDirsLock",
];

fn lock(e: &mut Engine, id: u64, name: &str) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJECT)?;
    assign(e, id, OWNER, name, OBJECT, Value::Reference(lock))
}
fn initial_fields(e: &mut Engine, id: u64, slots: i32) -> Result<(), Error> {
    for name in LOCKS {
        lock(e, id, name)?;
    }
    for (field, ty) in [
        ("mServiceCache", "[Ljava/lang/Object;"),
        ("mServiceInitializationStateArray", "[I"),
    ] {
        let array = arrays::allocate(e, OWNER, ty, slots)?;
        assign(e, id, OWNER, field, ty, Value::Reference(array))?;
    }
    lock(e, id, "mDeviceIdListenerLock")
}
fn resolver(
    e: &mut Engine,
    context: u64,
    thread: u64,
    package: u64,
    op_name: u64,
) -> Result<u64, Error> {
    construct(e, &[RESOLVER, CHILD], |e, id, owner| {
        if owner == CHILD {
            return assign(
                e,
                id,
                CHILD,
                "mMainThread",
                THREAD_T,
                Value::Reference(thread),
            );
        }
        let random = e.new_java_random(None)?;
        assign(
            e,
            id,
            owner,
            "mRandom",
            "Ljava/util/Random;",
            Value::Reference(random),
        )?;
        assign(e, id, owner, "mContext", CONTEXT, Value::Reference(context))?;
        assign(
            e,
            id,
            owner,
            "mPackageName",
            STRING,
            Value::Reference(op_name),
        )?;
        let info = reference(e, package, PKG, "mApplicationInfo", APP)?;
        let Operand::Word(sdk) =
            fields::read_instance(e, RESOLVER, &member(INFO, "targetSdkVersion", "I"), 0, info)?
        else {
            return Err(Error::InvalidJavaField("targetSdkVersion".into()));
        };
        assign(
            e,
            id,
            owner,
            "mTargetSdkVersion",
            "I",
            Value::Int(sdk as i32),
        )
    })
}

impl Engine {
    /// Bind the observed number of cached service fetchers once per process.
    /// `SystemServiceRegistry.java`:1883–1884,2291–2292. No service instances
    /// are created or inferred from this number.
    pub fn configure_service_cache_slots(&mut self, slots: i32) -> Result<(), Error> {
        if slots <= 0 || self.service_cache_slots.is_some() {
            return Err(Error::DeviceProfile(
                "invalid or already bound service cache length".into(),
            ));
        }
        self.service_cache_slots = Some(slots);
        Ok(())
    }
    /// Bind an observed non-visual `CachedServiceFetcher` index. This never
    /// initializes a service or supplies a default for an unknown name.
    pub fn bind_cached_service_index(&mut self, name: &str, index: i32) -> Result<(), Error> {
        let key: Vec<u16> = name.encode_utf16().collect();
        if key.is_empty()
            || !(0..self.service_cache_slots.unwrap_or(0)).contains(&index)
            || self.cached_service_indices.contains_key(&key)
            || self.cached_service_indices.values().any(|v| *v == index)
        {
            return Err(Error::DeviceProfile(
                "invalid or duplicate service cache binding".into(),
            ));
        }
        self.cached_service_indices.insert(key, index);
        Ok(())
    }
    /// Construct an application `ContextImpl` before resource assignment.
    /// The package remains detached and the context is not published.
    pub fn new_detached_context(
        &mut self,
        thread: u64,
        package: u64,
        override_name: u64,
    ) -> Result<u64, Error> {
        let slots = self
            .service_cache_slots
            .ok_or_else(|| Error::DeviceProfile("missing service cache length".into()))?;
        for (obj, class) in [(thread, THREAD), (package, PKG)] {
            if !self
                .java_instances
                .values
                .get(&obj)
                .is_some_and(|v| v.class == class && v.construction == Construction::Complete)
            {
                return Err(Error::InvalidJavaObject(format!(
                    "expected complete {class}"
                )));
            }
        }
        construct(self, &[BASE, OWNER], |e, id, owner| {
            if owner == BASE {
                return Ok(());
            }
            initial_fields(e, id, slots)?;
            assign(e, id, owner, "mOuterContext", CONTEXT, Value::Reference(id))?;
            let inputs = e.application_context_inputs(package, override_name)?;
            assign(
                e,
                id,
                owner,
                "mFlags",
                "I",
                Value::Int(inputs.storage_flags as i32),
            )?;
            for (name, ty, value) in [
                ("mMainThread", THREAD_T, thread),
                ("mUser", "Landroid/os/UserHandle;", inputs.user),
                ("mPackageInfo", "Landroid/app/LoadedApk;", package),
                (
                    "mResourcesManager",
                    "Landroid/app/ResourcesManager;",
                    inputs.resources_manager,
                ),
                ("mBasePackageName", STRING, inputs.base_package_name),
                ("mOpPackageName", STRING, inputs.op_package_name),
                ("mParams", "Landroid/content/ContextParams;", inputs.params),
                (
                    "mAttributionSource",
                    "Landroid/content/AttributionSource;",
                    inputs.attribution_source,
                ),
            ] {
                assign(e, id, owner, name, ty, Value::Reference(value))?;
            }
            let content = resolver(e, id, thread, package, inputs.op_package_name)?;
            assign(
                e,
                id,
                owner,
                "mContentResolver",
                "Landroid/app/ContextImpl$ApplicationContentResolver;",
                Value::Reference(content),
            )
        })
    }
}

#[cfg(test)]
pub(in crate::java) use tests::context_fixture;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::QueueBuild;
    fn get(e: &Engine, id: u64, key: &str) -> Value {
        e.java_instances.values[&id]
            .fields
            .iter()
            .find_map(|((_, field, _), v)| (field == key).then(|| v.clone()))
            .unwrap()
    }
    fn object(e: &Engine, id: u64, key: &str) -> u64 {
        let Value::Reference(v) = get(e, id, key) else {
            panic!("{key}")
        };
        assert_ne!(v, 0, "{key}");
        v
    }
    pub(in crate::java) fn context_fixture() -> (Engine, u64, u64, u64, u64, u64) {
        let (mut e, _, info) = super::super::tests::fixture();
        let base = e.new_string("example.app").unwrap();
        let op = e.new_string("example.ops").unwrap();
        assign(
            &mut e,
            info,
            "android/content/pm/PackageItemInfo",
            "packageName",
            STRING,
            Value::Reference(base),
        )
        .unwrap();
        assign(&mut e, info, INFO, "uid", "I", Value::Int(10000)).unwrap();
        assign(&mut e, info, INFO, "targetSdkVersion", "I", Value::Int(34)).unwrap();
        let package = e.new_detached_code_package(info).unwrap();
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
        e.configure_hardware_timeout(None).unwrap();
        e.prepare_main_looper().unwrap();
        let thread = e.new_detached_activity_thread().unwrap();
        assert!(e.new_detached_context(thread, package, 0).is_err());
        assert!(e.configure_service_cache_slots(-1).is_err());
        e.configure_service_cache_slots(3).unwrap();
        assert!(e.configure_service_cache_slots(9).is_err());
        assert!(e.new_detached_context(package, thread, 0).is_err());
        let first = e.new_detached_context(thread, package, 0).unwrap();
        (e, thread, package, base, op, first)
    }

    #[test]
    fn contexts_have_independent_service_gates_and_consistent_resolvers() {
        let (mut e, thread, package, base, op, first) = context_fixture();
        let second = e.new_detached_context(thread, package, op).unwrap();
        let app = new_default(&mut e, OWNER, "Landroid/app/Application;").unwrap();
        assert!(e.attach_application_context(app, package).is_err());
        e.attach_application_context(app, first).unwrap();
        assert_eq!(object(&e, app, "mBase"), first);
        assert_eq!(object(&e, app, "mLoadedApk"), package);
        let error = e.attach_application_context(app, second).unwrap_err();
        let thrown = error.uncaught_java_object().unwrap();
        assert_eq!(
            e.java_instances.values[&thrown].class,
            "java/lang/IllegalStateException"
        );
        assert!(error.to_string().contains("Base context already set"));
        assert_eq!(object(&e, app, "mBase"), first);
        let mut unique = std::collections::HashSet::new();
        for (context, name) in [(first, base), (second, op)] {
            assert!(e.java_instances.values[&context].finalizer.is_some());
            for key in LOCKS.into_iter().chain(["mDeviceIdListenerLock"]) {
                assert!(unique.insert(object(&e, context, key)));
            }
            let cache = object(&e, context, "mServiceCache");
            let gates = object(&e, context, "mServiceInitializationStateArray");
            assert!(unique.insert(cache) && unique.insert(gates));
            assert_eq!(arrays::length(&e, cache).unwrap(), 3);
            for index in 0..3 {
                assert_eq!(arrays::get_reference(&e, cache, index).unwrap(), 0);
            }
            assert_eq!(arrays::primitive_bytes(&e, gates).unwrap(), &[0; 12]);
            assert_eq!(object(&e, context, "mOuterContext"), context);
            assert_eq!(object(&e, context, "mBasePackageName"), base);
            assert_eq!(object(&e, context, "mOpPackageName"), name);
            assert_eq!(get(&e, context, "mResources"), Value::Reference(0));
            let content = object(&e, context, "mContentResolver");
            assert!(unique.insert(content) && unique.insert(object(&e, content, "mRandom")));
            assert_eq!(object(&e, content, "mContext"), context);
            assert_eq!(object(&e, content, "mMainThread"), thread);
            assert_eq!(object(&e, content, "mPackageName"), name);
            assert_eq!(get(&e, content, "mWrapped"), Value::Reference(0));
            assert_eq!(get(&e, content, "mTargetSdkVersion"), Value::Int(34));
        }
    }
}
