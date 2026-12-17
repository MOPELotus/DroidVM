//! Android 16 RateLimitingCache.java:46–65,80–102,109–154.
use super::{executors, math_random, new_default};
use crate::java::{
    assignability, atomic, classes,
    constructors::{assign, class_value::construct, throwable},
    instances::Construction,
    system_clock,
    values::Value,
};
use crate::{Engine, Error};
const CACHE: &str = "com/android/internal/util/RateLimitingCache";
const ENTRY: &str = "com/android/internal/util/RateLimitingCache$CachedValue";
const REFERENCE: &str = "Ljava/util/concurrent/atomic/AtomicReference;";
const COUNT: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const OBJECT: &str = "Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid rate limiting cache state".into())
}

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn value(e: &Engine, id: u64) -> Result<u64, Error> {
    match field(e, id, ENTRY, "value", OBJECT)? {
        Value::Reference(v) => Ok(v),
        _ => Err(invalid()),
    }
}

impl Engine {
    /// Allocate a guest rate limiter. A missing count uses the one-argument
    /// constructor, which allows one fetch per period.
    #[allow(clippy::cast_precision_loss)] // Java promotes (period / 2) to double.
    pub fn new_rate_limiting_cache(
        &mut self,
        period: i64,
        count: Option<i32>,
    ) -> Result<u64, Error> {
        let limit = count.unwrap_or(1);
        construct(self, &[CACHE], |e, id, owner| {
            let reference = new_default(e, owner, REFERENCE)?;
            assign(
                e,
                id,
                owner,
                "mCachedValue",
                REFERENCE,
                Value::Reference(reference),
            )?;
            assign(e, id, owner, "mPeriodMillis", "J", Value::Long(period))?;
            assign(e, id, owner, "mLimit", "I", Value::Int(limit))?;
            let offset = if limit > 1 && period > 1 {
                (math_random::next(e)? * (period / 2) as f64) as i64
            } else {
                0
            };
            assign(e, id, owner, "mRandomOffset", "J", Value::Long(offset))
        })
    }

    /// Run the fetch operation only when admitted by the guest cache.
    /// Both the fetched value and the result are guest references. Zero is null.
    pub fn rate_limited_value(
        &mut self,
        cache: u64,
        fetch: impl FnOnce(&mut Engine) -> Result<u64, Error>,
    ) -> Result<u64, Error> {
        get(
            self,
            cache,
            |e| {
                classes::initialize_engine(e, "android/os/SystemClock", e.current_tid)?;
                Ok(system_clock::sample_engine(e, "elapsedRealtime")? as i64)
            },
            fetch,
        )
    }
}

// The fetcher may reenter this cache. Perform the CAS against the snapshot
// taken before the fetch and read the winning entry on both paths.
fn get(
    e: &mut Engine,
    cache: u64,
    clock: impl FnOnce(&mut Engine) -> Result<i64, Error>,
    fetch: impl FnOnce(&mut Engine) -> Result<u64, Error>,
) -> Result<u64, Error> {
    let Value::Reference(reference) = field(e, cache, CACHE, "mCachedValue", REFERENCE)? else {
        return Err(invalid());
    };
    let cached = atomic::reference_get(e, reference)?;
    let Value::Long(period) = field(e, cache, CACHE, "mPeriodMillis", "J")? else {
        return Err(invalid());
    };
    let timestamp = if cached == 0 {
        0
    } else {
        let Value::Long(t) = field(e, cached, ENTRY, "timestamp", "J")? else {
            return Err(invalid());
        };
        t
    };
    if period < 0 && timestamp != 0 {
        return value(e, cached);
    }
    let Value::Long(offset) = field(e, cache, CACHE, "mRandomOffset", "J")? else {
        return Err(invalid());
    };
    let Value::Int(limit) = field(e, cache, CACHE, "mLimit", "I")? else {
        return Err(invalid());
    };
    let now = clock(e)?.wrapping_add(offset);
    let new_window = cached == 0 || now.wrapping_sub(timestamp) >= period;
    let counter = if new_window {
        None
    } else {
        let Value::Reference(count) = field(e, cached, ENTRY, "count", COUNT)? else {
            return Err(invalid());
        };
        if atomic::get_and_add(e, count, 1)? >= limit {
            let current = atomic::reference_get(e, reference)?;
            return value(e, current);
        }
        Some(count)
    };
    let fresh = fetch(e)?;
    if !assignability::reference(e, fresh, OBJECT)? {
        return Err(invalid());
    }
    let stamp = if limit > 1 {
        if period == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::divide_by_zero(e)?,
            });
        }
        now.wrapping_sub(now.wrapping_rem(period))
    } else {
        now
    };
    let entry = construct(e, &[ENTRY], |e, id, owner| {
        assign(e, id, owner, "value", OBJECT, Value::Reference(fresh))?;
        assign(e, id, owner, "timestamp", "J", Value::Long(stamp))?;
        let count = match counter {
            Some(c) => c,
            None => executors::counter(e, ENTRY, 1)?,
        };
        assign(e, id, owner, "count", COUNT, Value::Reference(count))
    })?;
    atomic::reference_compare_and_set(e, reference, cached, entry)?;
    let current = atomic::reference_get(e, reference)?;
    value(e, current)
}

#[cfg(test)]
mod tests;
