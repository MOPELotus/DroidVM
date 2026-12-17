//! Android 16 SystemServiceRegistry.java:2296–2365. A competing initializer
//! needs suspended DEX frames, so it cannot be treated as a cache miss.
use crate::java::{arrays, monitor};
use crate::{Engine, Error, ServiceFactory};

const NEW: i32 = 0;
const INITIALIZING: i32 = 1;
const READY: i32 = 2;
const NOT_FOUND: i32 = 3;

impl Engine {
    /// Register a constructor once for an explicitly bound cache slot.
    pub fn register_cached_service_factory(
        &mut self,
        name: &str,
        factory: ServiceFactory,
    ) -> Result<(), Error> {
        let key: Vec<u16> = name.encode_utf16().collect();
        let index = *self
            .cached_service_indices
            .get(&key)
            .ok_or_else(|| Error::DeviceProfile("service slot not bound".into()))?;
        self.cached_service_factories
            .try_reserve(1)
            .map_err(|_| Error::Allocation("service factory".into()))?;
        match self.cached_service_factories.entry(index) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(factory);
                Ok(())
            }
            std::collections::hash_map::Entry::Occupied(_) => {
                Err(Error::DeviceProfile("duplicate service factory".into()))
            }
        }
    }
}

fn state(e: &Engine, gates: u64, index: i32) -> Result<i32, Error> {
    let ("[I", bytes) = arrays::element(e, gates, index)? else {
        return Err(Error::InvalidJavaObject(
            "invalid service state array".into(),
        ));
    };
    Ok(i32::from_le_bytes(bytes.try_into().map_err(|_| {
        Error::InvalidJavaObject("invalid service state width".into())
    })?))
}

enum Lookup {
    Hit(u64),
    Create(ServiceFactory),
}

pub(super) fn resolve(
    e: &mut Engine,
    ctx: u64,
    index: i32,
    cache: u64,
    gates: u64,
) -> Result<u64, Error> {
    let lookup = monitor::synchronized(e, cache, |e| {
        let service = arrays::get_reference(e, cache, index)?;
        if service != 0 {
            return Ok(Lookup::Hit(service));
        }
        match state(e, gates, index)? {
            NEW | READY | NOT_FOUND => {}
            INITIALIZING => {
                return Err(Error::JavaLinkingUnavailable(
                    "service initialization requires wait".into(),
                ))
            }
            _ => return Err(Error::InvalidJavaObject("invalid service state".into())),
        }
        let factory = *e.cached_service_factories.get(&index).ok_or_else(|| {
            Error::JavaLinkingUnavailable("system service requires initialization".into())
        })?;
        arrays::put_element(e, gates, index, "[I", &INITIALIZING.to_le_bytes())?;
        Ok(Lookup::Create(factory))
    })?;
    let factory = match lookup {
        Lookup::Hit(id) => return Ok(id),
        Lookup::Create(f) => f,
    };
    let result = factory(e, ctx).and_then(|value| {
        if crate::java::is_reference_or_null(e, value) {
            Ok(value)
        } else {
            Err(Error::InvalidJavaObject(
                "invalid service factory reference".into(),
            ))
        }
    });
    monitor::synchronized_notify_all(e, cache, |e| {
        let (id, gate) = match &result {
            Ok(id) => (*id, READY),
            Err(_) => (0, NOT_FOUND),
        };
        arrays::put_reference(e, cache, index, id)?;
        arrays::put_element(e, gates, index, "[I", &gate.to_le_bytes())
    })?;
    result
}

#[cfg(test)]
mod tests {
    use super::super::{cached_service, read_ref, IMPL};
    use super::*;
    use crate::java::application::context_fixture;
    use crate::java::bytecode::Register;

    fn fields(e: &mut Engine, id: u64) -> (u64, u64) {
        (
            read_ref(e, id, IMPL, "mServiceCache", "[Ljava/lang/Object;").unwrap(),
            read_ref(e, id, IMPL, "mServiceInitializationStateArray", "[I").unwrap(),
        )
    }
    fn lookup(e: &mut Engine, id: u64) -> Result<u64, Error> {
        let name = e.new_string("example")?;
        cached_service(e, id, &[Register::Reference(name)])
    }
    fn factory(e: &mut Engine, id: u64) -> Result<u64, Error> {
        let (cache, gates) = fields(e, id);
        assert!(monitor::unlocked(e, cache)?);
        assert_eq!(state(e, gates, 0)?, INITIALIZING);
        assert!(
            matches!(lookup(e,id),Err(Error::JavaLinkingUnavailable(s)) if s=="service initialization requires wait")
        );
        e.new_string("example service")
    }
    #[test]
    fn initialize_outside_lock_and_recreate_after_eviction() {
        let (mut e, thread, pkg, _, _, ctx) = context_fixture();
        assert!(e
            .register_cached_service_factory("example", factory)
            .is_err());
        e.bind_cached_service_index("example", 0).unwrap();
        e.register_cached_service_factory("example", factory)
            .unwrap();
        assert!(e
            .register_cached_service_factory("example", |_, _| panic!())
            .is_err());
        let (cache, gates) = fields(&mut e, ctx);
        let service = lookup(&mut e, ctx).unwrap();
        assert_ne!(service, 0);
        assert_eq!(lookup(&mut e, ctx).unwrap(), service);
        assert_eq!(state(&e, gates, 0).unwrap(), READY);
        assert!(monitor::unlocked(&e, cache).unwrap());
        let other = e.new_detached_context(thread, pkg, 0).unwrap();
        assert_ne!(lookup(&mut e, other).unwrap(), service);
        arrays::put_reference(&mut e, cache, 0, 0).unwrap();
        assert_ne!(lookup(&mut e, ctx).unwrap(), service);
    }
    #[test]
    fn failed_and_null_factories_publish_distinct_retryable_states() {
        for expected in [NOT_FOUND, READY] {
            let (mut e, _, _, _, _, ctx) = context_fixture();
            let (cache, gates) = fields(&mut e, ctx);
            e.bind_cached_service_index("example", 0).unwrap();
            let create: ServiceFactory = if expected == READY {
                |_, _| Ok(0)
            } else {
                |_, _| Err(Error::JavaLinkingUnavailable("factory failed".into()))
            };
            e.register_cached_service_factory("example", create)
                .unwrap();
            for _ in 0..2 {
                let result = lookup(&mut e, ctx);
                if expected == READY {
                    assert_eq!(result.unwrap(), 0);
                } else {
                    assert!(
                        matches!(result,Err(Error::JavaLinkingUnavailable(s)) if s=="factory failed")
                    );
                }
                assert_eq!(state(&e, gates, 0).unwrap(), expected);
                assert_eq!(arrays::get_reference(&e, cache, 0).unwrap(), 0);
                assert!(monitor::unlocked(&e, cache).unwrap());
            }
        }
    }

    #[test]
    fn invalid_reference_does_not_leave_the_service_initializing() {
        let (mut e, _, _, _, _, ctx) = context_fixture();
        let (cache, gates) = fields(&mut e, ctx);
        e.bind_cached_service_index("example", 0).unwrap();
        e.register_cached_service_factory("example", |_, _| Ok(u64::MAX))
            .unwrap();
        assert!(matches!(
            lookup(&mut e, ctx),
            Err(Error::InvalidJavaObject(_))
        ));
        assert_eq!(state(&e, gates, 0).unwrap(), NOT_FOUND);
        assert_eq!(arrays::get_reference(&e, cache, 0).unwrap(), 0);
        assert!(monitor::unlocked(&e, cache).unwrap());
    }
}
