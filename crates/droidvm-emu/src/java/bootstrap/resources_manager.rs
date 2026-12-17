//! Android 16 ResourcesManager.java:82–145,298,376–419,1939 and
//! LocaleConfig.java:74–86,179–182. No asset loading or package registration.
use super::{array_map, class_value::new_default, finalizers::new_queue};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const RM: &str = "android/app/ResourcesManager";
const TY: &str = "Landroid/app/ResourcesManager;";
const HANDLER: &str = "android/app/ResourcesManager$UpdateHandler";
const LOCALE: &str = "android/app/LocaleConfig";
const LIST: &str = "Landroid/os/LocaleList;";
const MAP: &str = "Landroid/util/ArrayMap;";
const ARRAY: &str = "Ljava/util/ArrayList;";
const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";

fn locale_config(e: &mut Engine) -> Result<u64, Error> {
    let owner = "android/os/LocaleList";
    classes::initialize_engine(e, owner, e.current_tid)?;
    let Value::Reference(list) =
        e.java_methods.classes[owner].fields[&("sEmptyLocaleList".into(), LIST.into())]
    else {
        return Err(Error::InvalidJavaField("sEmptyLocaleList".into()));
    };
    if list == 0 {
        return Err(Error::InvalidJavaObject("missing empty locale list".into()));
    }
    construct(e, &[LOCALE], |e, id, c| {
        assign(e, id, c, "mStatus", "I", Value::Int(0))?;
        assign(e, id, c, "mLocales", LIST, Value::Reference(list))
    })
}

fn manager(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[RM], |e, id, c| {
        let put =
            |e: &mut Engine, key, ty, value| assign(e, id, c, key, ty, Value::Reference(value));
        for (name, ty) in [
            ("mLock", "Ljava/lang/Object;"),
            ("mResConfiguration", "Landroid/content/res/Configuration;"),
            ("mResourceImpls", MAP),
            ("mResourceReferences", ARRAY),
            ("mResourcesReferencesQueue", QUEUE),
            ("mAllResourceReferences", ARRAY),
            ("mAllResourceReferencesQueue", QUEUE),
            ("mLocaleConfig", "Landroid/app/LocaleConfig;"),
            ("mSharedLibAssetsMap", MAP),
            ("mCachedApkAssets", MAP),
            ("mActivityResourceReferences", "Ljava/util/WeakHashMap;"),
            (
                "mUpdateCallbacks",
                "Landroid/app/ResourcesManager$UpdateHandler;",
            ),
            ("mApplicationOwnedApks", "Landroid/util/ArraySet;"),
        ] {
            let value = match ty {
                MAP => array_map::create(e, 0)?,
                QUEUE => new_queue(e)?,
                "Landroid/app/LocaleConfig;" => locale_config(e)?,
                "Landroid/app/ResourcesManager$UpdateHandler;" => {
                    construct(e, &[HANDLER], |e, handler, class| {
                        assign(e, handler, class, "this$0", TY, Value::Reference(id))
                    })?
                }
                _ => new_default(e, c, ty)?,
            };
            put(e, name, ty, value)?;
        }
        Ok(())
    })
}

impl Engine {
    /// Resolve the VM-local Android resource manager singleton. Resource
    /// tables and application assets are loaded separately.
    pub fn resources_manager(&mut self) -> Result<u64, Error> {
        let target = MemberReference {
            owner: TY.into(),
            name: "sResourcesManager".into(),
            descriptor: TY.into(),
        };
        let current = |vm: &mut Engine| match fields::read(vm, RM, &target, 2)? {
            Operand::Reference(id) => Ok(id),
            _ => Err(Error::InvalidJavaField("sResourcesManager".into())),
        };
        let id = current(self)?;
        if id != 0 {
            return Ok(id);
        }
        let mirror = self.intern_class(RM)?;
        monitor::synchronized(self, mirror, |e| {
            let old = current(e)?;
            if old != 0 {
                return Ok(old);
            }
            let new = manager(e)?;
            fields::write(e, RM, "getInstance", &target, 2, Operand::Reference(new))?;
            Ok(new)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manager_only_publishes_a_complete_singleton_with_independent_caches() {
        let mut e = Engine::new().unwrap();
        assert!(e.resources_manager().is_err());
        assert_eq!(
            e.java_methods.classes[RM].fields[&("sResourcesManager".into(), TY.into())],
            Value::Reference(0)
        );
        crate::jni::start_main(&mut e).unwrap();
        let id = e.resources_manager().unwrap();
        assert_eq!(id, e.resources_manager().unwrap());
        let get = |obj, key: &str, ty: &str| {
            let obj = &e.java_instances.values[&obj];
            let Value::Reference(value) = obj.fields[&(obj.class.clone(), key.into(), ty.into())]
            else {
                panic!()
            };
            value
        };
        let mut refs = std::collections::HashSet::new();
        for (name, ty) in [
            ("mResourceImpls", MAP),
            ("mCachedApkAssets", MAP),
            ("mSharedLibAssetsMap", MAP),
            ("mResourceReferences", ARRAY),
            ("mAllResourceReferences", ARRAY),
            ("mResourcesReferencesQueue", QUEUE),
            ("mAllResourceReferencesQueue", QUEUE),
        ] {
            let value = get(id, name, ty);
            assert_ne!(value, 0);
            assert!(refs.insert(value));
        }
        let handler = get(
            id,
            "mUpdateCallbacks",
            "Landroid/app/ResourcesManager$UpdateHandler;",
        );
        assert_eq!(get(handler, "this$0", TY), id);
        let locale = get(id, "mLocaleConfig", "Landroid/app/LocaleConfig;");
        assert_eq!(
            Value::Reference(get(locale, "mLocales", LIST)),
            e.java_methods.classes["android/os/LocaleList"].fields
                [&("sEmptyLocaleList".into(), LIST.into())]
        );
    }
}
