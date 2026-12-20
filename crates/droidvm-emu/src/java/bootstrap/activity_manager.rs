//! Android 16 ActivityManager.java:154,159,232–281,1270,1343–1344,5779–5796.
mod instance;
pub(in crate::java) mod processes;
mod service;
use super::{class_value::store, new_default};
use crate::java::{
    classes,
    constructors::class_value::construct,
    fields::{self, Operand},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/app/ActivityManager";
const SINGLETON: &str = "android/util/Singleton";
const HOLDER: &str = "Landroid/util/Singleton;";
const RATE: &str = "Lcom/android/internal/util/RateLimitingCache;";
const QUERY: &str = "Landroid/os/IpcDataCache$QueryHandler;";

fn publish(e: &mut Engine, name: &str, ty: &str, id: u64) -> Result<(), Error> {
    store(e, OWNER, name, ty, Operand::Reference(id))
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let tag = e.intern_utf16_string(&"ActivityManager".encode_utf16().collect::<Vec<_>>())?;
    publish(e, "TAG", "Ljava/lang/String;", tag)?;
    store(e, OWNER, "sSystemReady", "Z", Operand::Word(0))?;
    for (name, count) in [
        ("mRunningProcessesCache", Some(4)),
        ("mErrorProcessesCache", Some(2)),
        ("mMemoryInfoCache", None),
    ] {
        let cache = e.new_rate_limiting_cache(10, count)?;
        publish(e, name, RATE, cache)?;
    }
    let memory = "Landroid/app/ActivityManager$MemoryInfo;";
    let info = new_default(e, OWNER, memory)?;
    publish(e, "mRateLimitedMemInfo", memory, info)?;
    let state_cache = e.new_rate_limiting_cache(10, Some(2))?;
    publish(e, "mMyMemoryStateCache", RATE, state_cache)?;
    let process = "Landroid/app/ActivityManager$RunningAppProcessInfo;";
    let state = new_default(e, OWNER, process)?;
    publish(e, "mRateLimitedMemState", process, state)?;
    let query = construct(
        e,
        &[
            "android/app/PropertyInvalidatedCache$QueryHandler",
            "android/os/IpcDataCache$QueryHandler",
            "android/app/ActivityManager$1",
        ],
        |_, _, _| Ok(()),
    )?;
    publish(e, "mGetCurrentUserIdQuery", QUERY, query)?;
    let current = e.new_current_user_cache(query)?;
    publish(
        e,
        "mGetCurrentUserIdCache",
        "Landroid/os/IpcDataCache;",
        current,
    )?;
    // UserHandle.java:82 (USER_NULL is a compile-time constant).
    store(
        e,
        OWNER,
        "sCurrentUser$ravenwood",
        "I",
        Operand::Word(-10_000_i32 as u32),
    )?;
    let force = crate::java::bytecode::system_properties::boolean(
        e.properties.text("debug.force_low_ram"),
        0,
    );
    store(
        e,
        OWNER,
        "DEVELOPMENT_FORCE_LOW_RAM",
        "Z",
        Operand::Word(force),
    )?;
    let holder = construct(
        e,
        &[SINGLETON, "android/app/ActivityManager$4"],
        |_, _, _| Ok(()),
    )?;
    publish(e, "IActivityManagerSingleton", HOLDER, holder)
}

// Singleton.java:39–48. A null result or an exception leaves creation
// eligible for another attempt. Keep the guest monitor while calling create.
fn get(
    e: &mut Engine,
    id: u64,
    create: impl FnOnce(&mut Engine) -> Result<u64, Error>,
) -> Result<u64, Error> {
    monitor::synchronized(e, id, |e| {
        let field = MemberReference {
            owner: HOLDER.into(),
            name: "mInstance".into(),
            descriptor: "Ljava/lang/Object;".into(),
        };
        match fields::read_instance(e, SINGLETON, &field, 2, id)? {
            Operand::Reference(0) => {
                let value = create(e)?;
                fields::write_instance(
                    e,
                    SINGLETON,
                    "get",
                    &field,
                    2,
                    id,
                    Operand::Reference(value),
                )?;
                Ok(value)
            }
            Operand::Reference(instance) => Ok(instance),
            _ => Err(Error::InvalidJavaField(field.name)),
        }
    })
}

fn holder(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: "IActivityManagerSingleton".into(),
        descriptor: HOLDER.into(),
    };
    match fields::read(e, OWNER, &field, 2)? {
        Operand::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaField(field.name)),
    }
}

impl Engine {
    /// Android 16 ActivityManager.java:1759–1763, RoSystemProperties.java:48–49.
    /// The read-only property short-circuits the debuggable build check.
    pub fn is_low_ram_device(&mut self) -> Result<bool, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if crate::java::bytecode::system_properties::boolean(
            self.properties.text("ro.config.low_ram"),
            0,
        ) != 0
        {
            return Ok(true);
        }
        if !self
            .build_debuggable
            .ok_or_else(|| Error::DeviceProfile("missing Build.IS_DEBUGGABLE".into()))?
        {
            return Ok(false);
        }
        let field = MemberReference {
            owner: format!("L{OWNER};"),
            name: "DEVELOPMENT_FORCE_LOW_RAM".into(),
            descriptor: "Z".into(),
        };
        match fields::read(self, OWNER, &field, 3)? {
            Operand::Word(value) => Ok(value != 0),
            _ => Err(Error::InvalidJavaField(field.name)),
        }
    }

    /// Run the guest framework's activity service lookup through its singleton.
    /// A cached Binder still requires the AIDL interface before it can serve calls.
    pub fn activity_manager_service(&mut self) -> Result<u64, Error> {
        let id = holder(self)?;
        let service = get(self, id, |e| {
            let activity = e.intern_utf16_string(&"activity".encode_utf16().collect::<Vec<_>>())?;
            let binder = e.service_manager_get_service(activity)?;
            service::as_interface(e, binder)
        })?;
        // Generic Singleton.get() returns Object. ActivityManager.getService
        // casts that reference back to IActivityManager on cache hits too.
        if !crate::java::assignability::reference(self, service, service::TYPE)? {
            return Err(Error::InvalidJavaObject(
                "invalid activity manager singleton".into(),
            ));
        }
        Ok(service)
    }
}

#[cfg(test)]
mod tests;
