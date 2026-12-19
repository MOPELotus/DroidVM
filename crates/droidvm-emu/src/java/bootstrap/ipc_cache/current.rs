//! ActivityManager.java:259–280, IpcDataCache.java:342–345 and
//! PropertyInvalidatedCache.java:403–474,1257–1329,1410–1417.
pub(super) mod nonce;
use super::{
    super::{process, weak_map},
    new_default, required, CACHES, DISABLED, OBJECT, PIC,
};
use crate::java::{
    arrays, assignability,
    bytecode::{hash_set, Register, Returned},
    classes,
    constructors::{assign, class_value::construct},
    instances::Construction,
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const IPC: &str = "android/os/IpcDataCache";
const MAP: &str = "android/app/PropertyInvalidatedCache$CacheMap";
const STRING: &str = "Ljava/lang/String;";
const QUERY: &str = "Landroid/os/IpcDataCache$QueryHandler;";
const SPARSE: &str = "Landroid/util/SparseArray;";
const SEEN: &str = "Landroid/util/SparseBooleanArray;";
const SHADOW: &str = "Landroid/util/ArraySet;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid IPC cache state".into())
}

fn reference(e: &Engine, field: &str, ty: &str) -> Result<u64, Error> {
    match e.java_methods.classes[PIC]
        .fields
        .get(&(field.into(), ty.into()))
    {
        Some(&Value::Reference(id)) if id != 0 => Ok(id),
        _ => Err(invalid()),
    }
}

fn flag(e: &Engine, field: &str) -> Result<bool, Error> {
    match e.java_methods.classes[PIC]
        .fields
        .get(&(field.into(), "Z".into()))
    {
        Some(&Value::Boolean(value)) => Ok(value),
        _ => Err(invalid()),
    }
}

fn uid_map(e: &mut Engine, cache: u64, isolate: bool, statistics: bool) -> Result<u64, Error> {
    construct(e, &[MAP], |e, id, owner| {
        assign(
            e,
            id,
            owner,
            "this$0",
            "Landroid/app/PropertyInvalidatedCache;",
            Value::Reference(cache),
        )?;
        let initial = new_default(e, owner, SPARSE)?;
        assign(e, id, owner, "mCache", SPARSE, Value::Reference(initial))?;
        assign(e, id, owner, "mIsolated", "Z", Value::Boolean(isolate))?;
        assign(e, id, owner, "mStatistics", "Z", Value::Boolean(statistics))?;
        if statistics {
            for (field, ty) in [("mUidSeen", SEEN), ("mShadowCache", SHADOW)] {
                let child = new_default(e, owner, ty)?;
                assign(e, id, owner, field, ty, Value::Reference(child))?;
            }
        }
        classes::initialize_engine(e, "android/os/Process", e.current_tid)?;
        let Returned::Word(uid) = process::invoke(e, "myUid", &[])? else {
            return Err(invalid());
        };
        assign(e, id, owner, "mSelfUid", "I", Value::Int(uid as i32))
    })
}

fn register(e: &mut Engine, id: u64, lock: u64, name: u64) -> Result<(), Error> {
    let global = reference(e, "sGlobalLock", OBJECT)?;
    monitor::synchronized(e, global, |e| {
        let disabled = reference(e, "sDisabledKeys", DISABLED)?;
        let target = MemberReference {
            owner: DISABLED.into(),
            name: "contains".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let Some(Returned::Word(present)) =
            hash_set::invoke(e, &target, disabled, &[Register::Reference(name)])?
        else {
            return Err(invalid());
        };
        if present != 0 {
            // disableInstance and clear take the same lock. This fresh map
            // and its optional shadow set have no entries to remove.
            monitor::synchronized(e, lock, |e| {
                assign(e, id, PIC, "mDisabled", "Z", Value::Boolean(true))?;
                monitor::synchronized(e, lock, |e| {
                    assign(e, id, PIC, "mClears", "J", Value::Long(1))
                })
            })?;
        }
        let caches = reference(e, "sCaches", CACHES)?;
        weak_map::insert_fresh(e, caches, id, 0)
    })
}

impl Engine {
    /// Construct the one-entry IPC cache from Android's `ActivityManager`,
    /// using the supplied guest query handler. No query runs here.
    pub fn new_current_user_cache(&mut self, query: u64) -> Result<u64, Error> {
        if !self.java_instances.values.get(&query).is_some_and(|v| {
            v.construction == Construction::Complete
                && v.constructed_owners
                    .contains("android/os/IpcDataCache$QueryHandler")
        }) || !assignability::reference(self, query, QUERY)?
        {
            return Err(invalid());
        }
        classes::initialize_engine(self, IPC, self.current_tid)?;
        let settings = Settings::read(self)?;
        let name =
            self.intern_utf16_string(&"CurrentUserIdCache".encode_utf16().collect::<Vec<_>>())?;
        construct(self, &[PIC, IPC], |e, id, owner| {
            if owner != PIC {
                return Ok(());
            }
            settings.init(e, id, name, "getCurrentUserId", 1, |_, _| Ok(query))
        })
    }
}

// Both framework callers keep the default Args for isolation, nulls and test mode.
pub(super) struct Settings {
    isolate: bool,
    statistics: bool,
}
impl Settings {
    pub(super) fn read(e: &Engine) -> Result<Self, Error> {
        let flags = e.java_methods.ipc_cache_flags.ok_or_else(invalid)?;
        let isolate = required(flags.pic_isolate_cache_by_uid, "pic_isolate_cache_by_uid")?;
        let statistics = required(
            flags.pic_isolated_cache_statistics,
            "pic_isolated_cache_statistics",
        )? && isolate;
        e.application_uid
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
        Ok(Self {
            isolate,
            statistics,
        })
    }
    pub(super) fn init(
        &self,
        e: &mut Engine,
        id: u64,
        name: u64,
        api: &str,
        max: i32,
        computer: impl FnOnce(&mut Engine, u64) -> Result<u64, Error>,
    ) -> Result<(), Error> {
        let Self {
            isolate,
            statistics,
        } = *self;
        let lock = new_default(e, PIC, OBJECT)?;
        assign(e, id, PIC, "mLock", OBJECT, Value::Reference(lock))?;
        let skips = arrays::allocate(e, PIC, "[J", 4)?;
        assign(e, id, PIC, "mSkips", "[J", Value::Reference(skips))?;
        let property = nonce::system_key(e, api)?;
        assign(
            e,
            id,
            PIC,
            "mPropertyName",
            STRING,
            Value::Reference(property),
        )?;
        assign(e, id, PIC, "mCacheName", STRING, Value::Reference(name))?;
        let nonce = nonce::handler(e, property)?;
        assign(
            e,
            id,
            PIC,
            "mNonce",
            "Landroid/app/PropertyInvalidatedCache$NonceHandler;",
            Value::Reference(nonce),
        )?;
        assign(e, id, PIC, "mMaxEntries", "I", Value::Int(max))?;
        let map = uid_map(e, id, isolate, statistics)?;
        assign(
            e,
            id,
            PIC,
            "mCache",
            "Landroid/app/PropertyInvalidatedCache$CacheMap;",
            Value::Reference(map),
        )?;
        let query = computer(e, id)?;
        assign(
            e,
            id,
            PIC,
            "mComputer",
            "Landroid/app/PropertyInvalidatedCache$QueryHandler;",
            Value::Reference(query),
        )?;
        register(e, id, lock, name)
    }
}
