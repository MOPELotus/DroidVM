//! Android 16 NativeAllocationRegistry.java:504–546,565–598.
//! Explicit cleanup for registered allocations. The caller supplies the
//! release operation. Guest identifiers are never called as host pointers.
use super::OWNER;
use crate::java::{
    atomic::add_bound_int,
    constructors::{assign, class_value::construct},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};

const THUNK: &str = "libcore/util/NativeAllocationRegistry$CleanerThunk";
const RUNNER: &str = "libcore/util/NativeAllocationRegistry$CleanerRunner";
const REG: &str = "Llibcore/util/NativeAllocationRegistry;";
const CLEANER: &str = "Lsun/misc/Cleaner;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid native allocation registration".into())
}
fn get(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|o| o.class == owner && o.construction == Construction::Complete)
        .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn metadata(e: &mut Engine, registry: u64) -> Result<(u64, u64), Error> {
    let (Value::Long(size), Value::Long(free)) = (
        get(e, registry, OWNER, "size", "J")?,
        get(e, registry, OWNER, "freeFunction", "J")?,
    ) else {
        return Err(invalid());
    };
    if size < 0 || free == 0 {
        return Err(invalid());
    }
    if size & 1 != 0 && size >= 300_000 {
        return Err(Error::JavaLinkingUnavailable(
            "immediate malloc allocation notification".into(),
        ));
    }
    add_bound_int(e, OWNER, "COUNTER", "counter", registry, 0)?;
    Ok((size as u64, free as u64))
}

impl Engine {
    /// Guest VM accounting for explicitly tracked non-malloc allocations.
    pub fn registered_native_bytes(&self) -> u64 {
        self.java_methods.registered_native_bytes
    }

    /// Attach an explicit cleaner to a registry. Ownership of
    /// the native allocation transfers only on success. Errors leave the
    /// caller responsible for releasing the allocation.
    pub fn track_native_allocation(
        &mut self,
        registry: u64,
        referent: u64,
        ptr: u64,
    ) -> Result<u64, Error> {
        if referent == 0 || ptr == 0 {
            return Err(invalid());
        }
        let (size, _) = metadata(self, registry)?;
        // VMRuntime.java:749–765, ART runtime/gc/heap.h:176–177. Model
        // the Android counter only up to the first native GC pressure check.
        let malloc = size & 1 != 0;
        let count = self
            .java_methods
            .malloc_allocation_count
            .wrapping_add(i32::from(malloc));
        if malloc && count % 64 == 0 {
            return Err(Error::JavaLinkingUnavailable(
                "ART malloc pressure check".into(),
            ));
        }
        let total = self
            .registered_native_bytes()
            .checked_add(if malloc { 0 } else { size })
            .ok_or_else(invalid)?;
        let thunk = construct(self, &[THUNK], |e, id, _| {
            assign(e, id, THUNK, "this$0", REG, Value::Reference(registry))
        })?;
        let cleaner = self.new_managed_cleaner(referent, thunk)?;
        let result = construct(self, &[RUNNER], |e, id, _| {
            assign(e, id, RUNNER, "cleaner", CLEANER, Value::Reference(cleaner))
        });
        let runner = match result {
            Ok(id) => id,
            Err(error) => {
                self.claim_cleaner_runnable(cleaner)?;
                return Err(error);
            }
        };
        assign(
            self,
            thunk,
            THUNK,
            "nativePtr",
            "J",
            Value::Long(ptr as i64),
        )?;
        add_bound_int(self, OWNER, "COUNTER", "counter", registry, 1)?;
        self.java_methods.malloc_allocation_count = count;
        self.java_methods.registered_native_bytes = total;
        Ok(runner)
    }

    /// Claim before dispatch. On failure the cleaner remains consumed and
    /// the allocation stays charged. Exceptions are surfaced to the caller.
    pub fn release_native_allocation(
        &mut self,
        runner: u64,
        release: impl FnOnce(u64, u64) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let Value::Reference(cleaner) = get(self, runner, RUNNER, "cleaner", CLEANER)? else {
            return Err(invalid());
        };
        let Some(thunk) = self.claim_cleaner_runnable(cleaner)? else {
            return Ok(false);
        };
        let (Value::Reference(registry), Value::Long(ptr)) = (
            get(self, thunk, THUNK, "this$0", REG)?,
            get(self, thunk, THUNK, "nativePtr", "J")?,
        ) else {
            return Err(invalid());
        };
        if ptr == 0 {
            return Err(invalid());
        }
        let (size, free) = metadata(self, registry)?;
        let remaining = self
            .registered_native_bytes()
            .checked_sub(if size & 1 != 0 { 0 } else { size })
            .ok_or_else(invalid)?;
        release(free, ptr as u64)?;
        add_bound_int(self, OWNER, "COUNTER", "counter", registry, -1)?;
        self.java_methods.registered_native_bytes = remaining;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Engine, u64, u64) {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let registry = e.new_boot_native_registry(0x1234, 500).unwrap();
        let object = e.new_string("allocation owner").unwrap();
        (e, registry, object)
    }
    #[test]
    fn releases_exactly_once_and_debits_after_dispatch() {
        let (mut e, reg, obj) = setup();
        let a = e.track_native_allocation(reg, obj, 123).unwrap();
        let b = e.track_native_allocation(reg, obj, 456).unwrap();
        assert_eq!(e.registered_native_bytes(), 1000);
        assert_eq!(get(&e, reg, OWNER, "counter", "I").unwrap(), Value::Int(2));
        let mut live = std::collections::HashSet::from([123, 456]);
        for (i, id) in [a, b].into_iter().enumerate() {
            assert!(e
                .release_native_allocation(id, |free, ptr| {
                    assert_eq!(free, 0x1234);
                    assert!(live.remove(&ptr));
                    Ok(())
                })
                .unwrap());
            assert!(!e.release_native_allocation(id, |_, _| panic!()).unwrap());
            assert_eq!(e.registered_native_bytes(), 500 * (1 - i as u64));
        }
        assert!(live.is_empty());
        assert_eq!(get(&e, reg, OWNER, "counter", "I").unwrap(), Value::Int(0));
    }

    #[test]
    fn malloc_notifications_leave_native_bytes_unchanged() {
        let (mut e, reg, obj) = setup();
        e.track_native_allocation(reg, obj, 123).unwrap();
        let malloc = e.new_malloced_registry(4321).unwrap();
        assert_eq!(
            get(&e, malloc, OWNER, "size", "J").unwrap(),
            Value::Long(99)
        );
        let runner = e.track_native_allocation(malloc, obj, 456).unwrap();
        assert_eq!(e.java_methods.malloc_allocation_count, 1);
        assert_eq!(e.registered_native_bytes(), 500);
        assert!(e
            .release_native_allocation(runner, |free, ptr| {
                assert_eq!((free, ptr), (4321, 456));
                Ok(())
            })
            .unwrap());
        assert!(!e
            .release_native_allocation(runner, |_, _| panic!())
            .unwrap());
        assert_eq!(e.registered_native_bytes(), 500);
        assert_eq!(e.java_methods.malloc_allocation_count, 1);
        e.java_methods.malloc_allocation_count = 63;
        assert!(matches!(
            e.track_native_allocation(malloc, obj, 789),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(e.java_methods.malloc_allocation_count, 63);
        assert_eq!(
            get(&e, malloc, OWNER, "counter", "I").unwrap(),
            Value::Int(0)
        );
    }

    #[test]
    fn failed_release_is_never_retried_or_reported_as_freed() {
        let (mut e, reg, obj) = setup();

        for args in [(reg, 0, 123), (reg, obj, 0), (obj, obj, 123)] {
            assert!(e.track_native_allocation(args.0, args.1, args.2).is_err());
        }
        assert_eq!(e.registered_native_bytes(), 0);
        let runner = e.track_native_allocation(reg, obj, 123).unwrap();
        assert!(e
            .release_native_allocation(runner, |_, _| Err(invalid()))
            .is_err());
        assert!(!e
            .release_native_allocation(runner, |_, _| panic!())
            .unwrap());
        assert_eq!(e.registered_native_bytes(), 500);
        assert_eq!(get(&e, reg, OWNER, "counter", "I").unwrap(), Value::Int(1));
    }
}
