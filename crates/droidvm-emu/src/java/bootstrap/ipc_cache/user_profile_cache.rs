//! UserManager.java:6907–6929 and PropertyInvalidatedCache.java:389–397,
//! 1318–1342,1367–1369. No query is issued during construction.
use super::{
    current::{nonce::system_key, Settings},
    store, Engine, Error, Operand, PIC,
};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    values::Value,
};
const USER: &str = "android/os/UserManager";
const CACHE: &str = "android/os/UserManager$1";
const COMPUTER: &str = "android/app/PropertyInvalidatedCache$DefaultComputer";
const FIELD: &str = "CACHE_KEY_STATIC_USER_PROPERTIES";
const STRING: &str = "Ljava/lang/String;";
const API: &str = "static_user_props";

pub(in crate::java::bootstrap) fn initialize(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, PIC, e.current_tid)?;
    let key = system_key(e, API)?;
    store(e, USER, FIELD, STRING, Operand::Reference(key))
}

fn default_computer(e: &mut Engine, cache: u64) -> Result<u64, Error> {
    construct(
        e,
        &[
            "android/app/PropertyInvalidatedCache$QueryHandler",
            COMPUTER,
        ],
        |e, id, owner| {
            if owner == COMPUTER {
                assign(
                    e,
                    id,
                    owner,
                    "mCache",
                    "Landroid/app/PropertyInvalidatedCache;",
                    Value::Reference(cache),
                )?;
            }
            Ok(())
        },
    )
}

pub(in crate::java) fn new_cache(e: &mut Engine, owner: u64) -> Result<u64, Error> {
    let Some(&Value::Reference(name)) = e
        .java_methods
        .classes
        .get(USER)
        .and_then(|c| c.fields.get(&(FIELD.into(), STRING.into())))
    else {
        return Err(Error::InvalidJavaObject(
            "missing user profile cache key".into(),
        ));
    };
    let settings = Settings::read(e)?;
    construct(e, &[PIC, CACHE], |e, id, base| {
        if base == PIC {
            assign(
                e,
                id,
                CACHE,
                "this$0",
                "Landroid/os/UserManager;",
                Value::Reference(owner),
            )?;
            settings.init(e, id, name, API, 32, default_computer)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::concurrent_map::tests::fixture, instances};
    use crate::{jni, strings, IpcCacheFlags};
    fn value(e: &Engine, id: u64, field: &str) -> Value {
        e.java_instances.values[&id]
            .fields
            .iter()
            .find(|((_, name, _), _)| name == field)
            .unwrap()
            .1
            .clone()
    }
    fn get(e: &Engine, id: u64, field: &str) -> u64 {
        let Value::Reference(id) = value(e, id, field) else {
            panic!("{field}")
        };
        assert_ne!(id, 0);
        id
    }
    fn setup(shared: bool) -> Engine {
        let mut e = fixture();
        jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        e.configure_ipc_cache_flags(IpcCacheFlags {
            application_shared_memory_enabled: Some(shared),
            pic_uses_shared_memory: shared.then_some(true),
            pic_isolate_cache_by_uid: Some(true),
            pic_isolated_cache_statistics: Some(true),
        })
        .unwrap();
        e
    }
    #[test]
    fn profile_caches_share_a_nonce_but_keep_separate_maps_and_computers() {
        for shared in [false, true] {
            let mut e = setup(shared);
            e.configure_application_uid(110_001).unwrap();
            let owner = instances::allocate(&mut e, USER, "Landroid/os/UserManager;").unwrap();
            let first = new_cache(&mut e, owner).unwrap();
            let other = instances::allocate(&mut e, USER, "Landroid/os/UserManager;").unwrap();
            let second = new_cache(&mut e, other).unwrap();
            assert_eq!(get(&e, first, "this$0"), owner);
            assert_eq!(get(&e, second, "this$0"), other);
            assert_eq!(get(&e, first, "mNonce"), get(&e, second, "mNonce"));
            for name in ["mLock", "mCache", "mComputer", "mPropertyName"] {
                assert_ne!(get(&e, first, name), get(&e, second, name));
            }
            assert_eq!(get(&e, first, "mCacheName"), get(&e, second, "mCacheName"));
            for cache in [first, second] {
                let computer = get(&e, cache, "mComputer");
                assert_eq!(e.java_instances.values[&computer].class, COMPUTER);
                assert_eq!(get(&e, computer, "mCache"), cache);
                assert_eq!(value(&e, cache, "mMaxEntries"), Value::Int(32));
                assert_eq!(
                    value(&e, get(&e, cache, "mCache"), "mSelfUid"),
                    Value::Int(110_001)
                );
                for field in ["mCacheName", "mPropertyName"] {
                    let id = get(&e, cache, field);
                    assert_eq!(
                        String::from_utf16(&strings::contents(&e, id).unwrap()).unwrap(),
                        "cache_key.system_server.static_user_props"
                    );
                }
            }
        }
    }
    #[test]
    fn profile_cache_requires_guest_uid_before_registration() {
        let mut e = setup(false);
        let owner = instances::allocate(&mut e, USER, "Landroid/os/UserManager;").unwrap();
        assert!(matches!(
            new_cache(&mut e, owner),
            Err(Error::DeviceProfile(_))
        ));
    }
}
