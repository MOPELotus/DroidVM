//! PropertyInvalidatedCache.java:647–700,908–914,950–973,1211–1248.
//! Construction chooses a backend. Both defer lookup until the first read.
use super::super::HANDLERS;
use super::{
    assign, construct, flag, invalid, monitor, new_default, reference, Engine, Error, Value,
    OBJECT, STRING,
};
use crate::{java::map_lookup, strings};

const BASE: &str = "android/app/PropertyInvalidatedCache$NonceHandler";
const SYS: &str = "android/app/PropertyInvalidatedCache$NonceSysprop";
const SHARED: &str = "android/app/PropertyInvalidatedCache$NonceSharedMem";
const PREFIX: &str = "cache_key.system_server.";

// PropertyInvalidatedCache.java:169–198 for the fixed ASCII framework APIs.
pub(in crate::java::bootstrap::ipc_cache) fn system_key(
    e: &mut Engine,
    api: &str,
) -> Result<u64, Error> {
    let mut key = String::from(PREFIX);
    for (i, c) in api.chars().enumerate() {
        if !c.is_ascii_alphanumeric() && c != '_' && c != '$' {
            return Err(invalid());
        }
        if i != 0 && c.is_ascii_uppercase() {
            key.push('_');
        }
        key.push(c.to_ascii_lowercase());
    }
    e.new_string(&key)
}

fn create(e: &mut Engine, name: u64, global: u64) -> Result<u64, Error> {
    let key = String::from_utf16(&strings::contents(e, name)?).map_err(|_| invalid())?;
    let short = key.strip_prefix(PREFIX).ok_or_else(invalid)?;
    let backend = if flag(e, "sSharedMemoryAvailable")? && short != "package_info" {
        SHARED
    } else {
        SYS
    };
    construct(e, &[BASE, backend], |e, id, owner| {
        if owner == BASE {
            let lock = new_default(e, BASE, OBJECT)?;
            assign(e, id, BASE, "mLock", OBJECT, Value::Reference(lock))?;
            assign(e, id, BASE, "mName", STRING, Value::Reference(name))?;
            monitor::synchronized(e, global, |e| {
                let mode = flag(e, "sTestMode")?;
                assign(e, id, BASE, "mTestMode", "Z", Value::Boolean(mode))
            })?;
        } else if owner == SHARED {
            assign(e, id, SHARED, "mHandle", "I", Value::Int(-1))?;
            let suffix = e.new_string(short)?;
            assign(
                e,
                id,
                SHARED,
                "mShortName",
                STRING,
                Value::Reference(suffix),
            )?;
        }
        Ok(())
    })
}

pub(super) fn handler(e: &mut Engine, name: u64) -> Result<u64, Error> {
    let map = reference(e, "sHandlers", HANDLERS)?;
    let first = map_lookup::get(e, map, name)?;
    if first != 0 {
        return Ok(first);
    }
    let global = reference(e, "sGlobalLock", OBJECT)?;
    monitor::synchronized(e, global, |e| {
        let next = map_lookup::get(e, map, name)?;
        if next != 0 {
            return Ok(next);
        }
        let id = create(e, name, global)?;
        map_lookup::put(e, map, name, id)?;
        Ok(id)
    })
}
