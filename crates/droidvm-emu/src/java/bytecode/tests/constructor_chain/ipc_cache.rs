use super::{install_boot_parent, new_child};
use crate::java::{
    arrays,
    bootstrap::concurrent_map::tests::fixture,
    bytecode::{hash_set, Register},
    classes, monitor,
    values::Value,
};
use crate::{jni, strings, Engine, Error, IpcCacheFlags};
use droidvm_apk::dex::MemberReference;

const PIC: &str = "android/app/PropertyInvalidatedCache";
const MAP: &str = "android/app/PropertyInvalidatedCache$CacheMap";
const SHARED: &str = "android/app/PropertyInvalidatedCache$NonceSharedMem";
const SYS: &str = "android/app/PropertyInvalidatedCache$NonceSysprop";

fn setup(shared: bool, isolation: Option<bool>, statistics: Option<bool>) -> (Engine, u64) {
    let mut e = fixture();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_ipc_cache_flags(IpcCacheFlags {
        application_shared_memory_enabled: Some(shared),
        pic_uses_shared_memory: shared.then_some(true),
        pic_isolate_cache_by_uid: isolation,
        pic_isolated_cache_statistics: statistics,
    })
    .unwrap();
    install_boot_parent(&mut e, "android/os/IpcDataCache$QueryHandler", "V", 0);
    let query = new_child(&mut e).unwrap();
    (e, query)
}

fn value(e: &Engine, id: u64, name: &str) -> Value {
    let mut fields = e.java_instances.values[&id]
        .fields
        .iter()
        .filter(|((_, key, _), _)| key == name);
    let v = fields.next().unwrap().1.clone();
    assert!(fields.next().is_none());
    v
}
fn get(e: &Engine, id: u64, name: &str) -> u64 {
    let Value::Reference(v) = value(e, id, name) else {
        panic!()
    };
    v
}
fn global(e: &Engine, field: &str, ty: &str) -> u64 {
    let Value::Reference(v) = e.java_methods.classes[PIC].fields[&(field.into(), ty.into())] else {
        panic!()
    };
    v
}
fn text(e: &Engine, id: u64, name: &str) -> String {
    String::from_utf16(&strings::contents(e, get(e, id, name)).unwrap()).unwrap()
}

#[test]
fn ipc_cache_uses_guest_uid_shares_nonce_and_registers_each_instance() {
    for (shared, isolation, stats) in [
        (true, true, true),
        (false, false, true),
        (true, true, false),
    ] {
        let (mut e, query) = setup(shared, Some(isolation), Some(stats));
        e.configure_application_uid(110_001).unwrap();
        let first = e.new_current_user_cache(query).unwrap();
        let other = e.new_current_user_cache(query).unwrap();
        assert_ne!(first, other);
        assert_ne!(get(&e, first, "mLock"), get(&e, other, "mLock"));
        assert_ne!(get(&e, first, "mCache"), get(&e, other, "mCache"));
        assert_eq!(value(&e, first, "mMaxEntries"), Value::Int(1));
        assert_eq!(get(&e, first, "mComputer"), query);
        assert_eq!(arrays::length(&e, get(&e, first, "mSkips")).unwrap(), 4);
        assert_eq!(text(&e, first, "mCacheName"), "CurrentUserIdCache");
        assert_eq!(
            text(&e, first, "mPropertyName"),
            "cache_key.system_server.get_current_user_id"
        );
        let nonce = get(&e, first, "mNonce");
        assert_eq!(nonce, get(&e, other, "mNonce"));
        assert_eq!(get(&e, nonce, "mName"), get(&e, first, "mPropertyName"));
        if shared {
            assert_eq!(e.java_instances.values[&nonce].class, SHARED);
            assert_eq!(value(&e, nonce, "mHandle"), Value::Int(-1));
            assert_eq!(get(&e, nonce, "mStore"), 0);
            assert_eq!(text(&e, nonce, "mShortName"), "get_current_user_id");
        } else {
            assert_eq!(e.java_instances.values[&nonce].class, SYS);
            assert_eq!(get(&e, nonce, "mHandle"), 0);
        }
        let map = get(&e, first, "mCache");
        assert_eq!(e.java_instances.values[&map].class, MAP);
        assert_eq!(get(&e, map, "this$0"), first);
        assert_eq!(value(&e, map, "mSelfUid"), Value::Int(110_001));
        assert_eq!(value(&e, map, "mIsolated"), Value::Boolean(isolation));
        assert_eq!(
            value(&e, map, "mStatistics"),
            Value::Boolean(isolation && stats)
        );
        for field in ["mShadowCache", "mUidSeen"] {
            assert_eq!(get(&e, map, field) != 0, isolation && stats);
        }
        let caches = global(&e, "sCaches", "Ljava/util/WeakHashMap;");
        assert_eq!(value(&e, caches, "size"), Value::Int(2));
        assert!(monitor::unlocked(&e, global(&e, "sGlobalLock", "Ljava/lang/Object;")).unwrap());
    }
}

#[test]
fn ipc_cache_requires_query_uid_and_both_constructor_flags() {
    for (isolation, stats) in [
        (None, Some(false)),
        (Some(false), None),
        (Some(true), Some(false)),
    ] {
        let (mut e, query) = setup(false, isolation, stats);
        if isolation.is_none() || stats.is_none() {
            e.configure_application_uid(10_002).unwrap();
        }
        assert!(e.new_current_user_cache(0).is_err());
        assert!(matches!(
            e.new_current_user_cache(query),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(
            value(&e, global(&e, "sCaches", "Ljava/util/WeakHashMap;"), "size"),
            Value::Int(0)
        );
    }
}

#[test]
fn ipc_cache_respects_previously_disabled_keys() {
    let (mut e, query) = setup(false, Some(true), Some(false));
    e.configure_application_uid(10_000).unwrap();
    classes::initialize_engine(&mut e, PIC, 1).unwrap();
    let owner = "Ljava/util/HashSet;";
    let set = global(&e, "sDisabledKeys", owner);
    let key = e.new_string("CurrentUserIdCache").unwrap();
    let target = MemberReference {
        owner: owner.into(),
        name: "add".into(),
        descriptor: "(Ljava/lang/Object;)Z".into(),
    };
    hash_set::invoke(&mut e, &target, set, &[Register::Reference(key)])
        .unwrap()
        .unwrap();
    let cache = e.new_current_user_cache(query).unwrap();
    assert_eq!(value(&e, cache, "mDisabled"), Value::Boolean(true));
    assert_eq!(value(&e, cache, "mClears"), Value::Long(1));
    assert!(monitor::unlocked(&e, get(&e, cache, "mLock")).unwrap());
}
