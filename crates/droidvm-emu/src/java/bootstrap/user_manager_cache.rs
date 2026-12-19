//! Android 16 UserManager.java:99,118–119,3894–6665. CachedPropertyProcessor.java:69–99
//! emits a public holder. CacheConfig.java:45–52,95–108 and CacheModifiers.java:28–38
//! select names and storage. IpcDataCacheComposer.java:64–70,126–138 allocates
//! locks eagerly and cache entries on the first query. See Default.java:35–56
//! and DefaultCache.java:26–27,96–97,166–167 for the processor's expected output.
use super::{class_value::store, new_default};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const OWNER: &str = "android/os/UserManagerCache";
const OBJECT: &str = "Ljava/lang/Object;";
const SHARED: [&str; 9] = [
    "sUserUnlockedLock",
    "sUserUnlockingOrUnlockedLock",
    "sUserInfoLock",
    "sUserPropertiesFromQueryLock",
    "sUserRestrictionFromQueryLock",
    "sProfilesLock",
    "sProfileIdsWithDisabledLock",
    "sEnabledProfileIdsLock",
    "sProfileParentLock",
];
const PER_INSTANCE: [&str; 2] = ["mQuietModeEnabledLock", "mUserSerialNumberLock"];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for name in SHARED {
        let lock = new_default(e, OWNER, OBJECT)?;
        store(e, OWNER, name, OBJECT, Operand::Reference(lock))?;
    }
    Ok(())
}

impl Engine {
    /// Construct the generated holder for `UserManager.mIpcDataCache`.
    pub fn new_user_manager_cache(&mut self) -> Result<u64, Error> {
        construct(self, &[OWNER], |e, id, owner| {
            for name in PER_INSTANCE {
                let lock = new_default(e, owner, OBJECT)?;
                assign(e, id, owner, name, OBJECT, Value::Reference(lock))?;
            }
            Ok(())
        })
    }
}

#[test]
fn generated_locks_are_distinct_and_ipc_caches_remain_lazy() {
    use crate::java::{classes::State, instances::Construction};
    let mut e = Engine::new().unwrap();
    let first = e.new_user_manager_cache().unwrap();
    let shared = e.java_methods.classes[OWNER].fields.clone();
    let second = e.new_user_manager_cache().unwrap();
    assert_ne!(first, second);
    assert_eq!(shared, e.java_methods.classes[OWNER].fields);
    assert_eq!(shared.len(), SHARED.len() * 2);
    let mut seen = std::collections::HashSet::new();
    let mut check = |name: &str, lock: &Value, cache: &Value| {
        let Value::Reference(id) = *lock else {
            panic!("{name}")
        };
        assert!(seen.insert(id), "{name}");
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.class, "java/lang/Object");
        assert_eq!(obj.construction, Construction::Complete);
        assert_eq!(cache, &Value::Reference(0), "{name}");
    };
    let ty = "Landroid/os/IpcDataCache;";
    for lock in SHARED {
        let key = lock.strip_suffix("Lock").unwrap();
        check(
            lock,
            &shared[&(lock.into(), OBJECT.into())],
            &shared[&(key.into(), ty.into())],
        );
    }
    for id in [first, second] {
        let fields = &e.java_instances.values[&id].fields;
        for lock in PER_INSTANCE {
            let key = lock.strip_suffix("Lock").unwrap();
            check(
                lock,
                &fields[&(OWNER.into(), lock.into(), OBJECT.into())],
                &fields[&(OWNER.into(), key.into(), ty.into())],
            );
        }
    }
    for name in [
        "android/os/IpcDataCache",
        "android/app/PropertyInvalidatedCache",
    ] {
        assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
    }
}
