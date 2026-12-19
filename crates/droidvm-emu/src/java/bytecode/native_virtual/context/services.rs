//! Android 16 SystemServiceRegistry.java:2296–2365. A competing initializer
//! needs suspended DEX frames, so it cannot be treated as a cache miss.
use crate::java::{arrays, bootstrap::log, classes, monitor};
use crate::{CachedService, Engine, Error, ServiceFactory};

const NEW: i32 = 0;
const INITIALIZING: i32 = 1;
const READY: i32 = 2;
const NOT_FOUND: i32 = 3;

// Android 16 Context.java:4647,4689,4720,4918,5471,5949,5959,5987.
// Only name public constants. Guest-supplied strings may contain private data.
pub(super) fn missing_binding(key: &[u16]) -> Error {
    for (value, constant) in [
        ("activity", "ACTIVITY_SERVICE"),
        ("power", "POWER_SERVICE"),
        ("window", "WINDOW_SERVICE"),
        ("statusbar", "STATUS_BAR_SERVICE"),
        ("input_method", "INPUT_METHOD_SERVICE"),
        ("user", "USER_SERVICE"),
        ("launcherapps", "LAUNCHER_APPS_SERVICE"),
        ("role", "ROLE_SERVICE"),
    ] {
        if key.iter().copied().eq(value.encode_utf16()) {
            return Error::JavaLinkingUnavailable(format!(
                "missing Context.{constant} cache binding"
            ));
        }
    }
    Error::JavaLinkingUnavailable("unknown system service cache binding".into())
}

impl Engine {
    pub(in crate::java) fn bind_cached_service_factory(
        &mut self,
        name: &str,
        slot: i32,
        factory: ServiceFactory,
    ) -> Result<(), Error> {
        self.bind_cached_service_index(name, slot)?;
        if let Err(error) = self.register_cached_service_factory(name, factory) {
            self.cached_service_indices
                .remove(&name.encode_utf16().collect::<Vec<_>>());
            return Err(error);
        }
        Ok(())
    }

    /// Register a constructor once for an explicitly bound cache slot.
    pub fn register_cached_service_factory(
        &mut self,
        name: &str,
        factory: ServiceFactory,
    ) -> Result<(), Error> {
        self.register_cached_service(name, CachedService::Factory(factory))
    }

    /// Model a bound cached fetcher whose `ServiceManager.getServiceOrThrow`
    /// raises `ServiceNotFoundException` for the same name on every attempt.
    pub fn register_missing_cached_service(&mut self, name: &str) -> Result<(), Error> {
        self.register_cached_service(name, CachedService::NotFound(name.into()))
    }

    fn register_cached_service(&mut self, name: &str, service: CachedService) -> Result<(), Error> {
        let key: Vec<u16> = name.encode_utf16().collect();
        let index = *self
            .cached_service_indices
            .get(&key)
            .ok_or_else(|| Error::DeviceProfile("service slot not bound".into()))?;
        self.cached_services
            .try_reserve(1)
            .map_err(|_| Error::Allocation("service factory".into()))?;
        match self.cached_services.entry(index) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(service);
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
    Create(CachedService),
}

// ServiceManager.java:198–204,420–423 and SystemServiceRegistry.java:2425–2434.
// configure_application_uid accepts only regular apps, so Log.w is the only
// reachable branch. Preserve the normal guest Log class initialization and sink.
fn on_service_not_found(e: &mut Engine, name: &str) -> Result<(), Error> {
    e.application_uid.ok_or_else(|| {
        Error::JavaLinkingUnavailable("missing guest UID for service warning".into())
    })?;
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    log::declared(
        e,
        log::OWNER,
        "w",
        "(Ljava/lang/String;Ljava/lang/String;)I",
    )?;
    let tag = e.intern_utf16_string(&"SystemServiceRegistry".encode_utf16().collect::<Vec<_>>())?;
    let message = e.new_string(&format!("No service published for: {name}"))?;
    log::invoke(e, "w", tag, message, None)?;
    Ok(())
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
        let service = e.cached_services.get(&index).cloned().ok_or_else(|| {
            Error::JavaLinkingUnavailable("system service requires initialization".into())
        })?;
        arrays::put_element(e, gates, index, "[I", &INITIALIZING.to_le_bytes())?;
        Ok(Lookup::Create(service))
    })?;
    // Some(0) is a successful null factory result (READY). None is the
    // caught ServiceNotFoundException (NOT_FOUND), also returned as null.
    let result = match lookup {
        Lookup::Hit(id) => return Ok(id),
        Lookup::Create(CachedService::NotFound(name)) => {
            on_service_not_found(e, &name).map(|()| None)
        }
        Lookup::Create(CachedService::Factory(factory)) => factory(e, ctx).and_then(|value| {
            if crate::java::is_reference_or_null(e, value) {
                Ok(Some(value))
            } else {
                Err(Error::InvalidJavaObject(
                    "invalid service factory reference".into(),
                ))
            }
        }),
    };
    monitor::synchronized_notify_all(e, cache, |e| {
        let (id, gate) = match &result {
            Ok(Some(id)) => (*id, READY),
            Ok(None) | Err(_) => (0, NOT_FOUND),
        };
        arrays::put_reference(e, cache, index, id)?;
        arrays::put_element(e, gates, index, "[I", &gate.to_le_bytes())
    })?;
    result.map(Option::unwrap_or_default)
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
    fn missing_bindings_name_only_exact_public_constants() {
        let (mut e, _, _, _, _, ctx) = context_fixture();
        for (value, reason) in [
            (
                "launcherapps",
                "missing Context.LAUNCHER_APPS_SERVICE cache binding",
            ),
            ("user", "missing Context.USER_SERVICE cache binding"),
            ("activity", "missing Context.ACTIVITY_SERVICE cache binding"),
            ("user\0private", "unknown system service cache binding"),
            ("LauncherApps", "unknown system service cache binding"),
        ] {
            let name = e.new_string(value).unwrap();
            assert!(
                matches!(cached_service(&mut e,ctx,&[Register::Reference(name)]),Err(Error::JavaLinkingUnavailable(s)) if s==reason)
            );
        }
        let (_, gates) = fields(&mut e, ctx);
        assert_eq!(state(&e, gates, 0).unwrap(), NEW);
    }

    #[test]
    fn missing_service_logs_a_guest_warning_per_attempt_and_retries() {
        let (mut e, _, _, _, _, ctx) = context_fixture();
        let (cache, gates) = fields(&mut e, ctx);
        assert!(e.register_missing_cached_service("example").is_err());
        e.bind_cached_service_index("example", 0).unwrap();
        assert!(matches!(
            lookup(&mut e, ctx),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(state(&e, gates, 0).unwrap(), NEW);
        e.register_missing_cached_service("example").unwrap();
        assert!(e
            .register_cached_service_factory("example", factory)
            .is_err());
        assert!(e.register_missing_cached_service("example").is_err());
        let before = e.main_log.records().len();
        let cached = e.new_string("cached").unwrap();
        arrays::put_reference(&mut e, cache, 0, cached).unwrap();
        assert_eq!(lookup(&mut e, ctx).unwrap(), cached);
        assert_eq!(e.main_log.records().len(), before);
        arrays::put_reference(&mut e, cache, 0, 0).unwrap();
        for attempt in 1..=2 {
            assert_eq!(lookup(&mut e, ctx).unwrap(), 0);
            assert_eq!(state(&e, gates, 0).unwrap(), NOT_FOUND);
            assert_eq!(arrays::get_reference(&e, cache, 0).unwrap(), 0);
            assert!(monitor::unlocked(&e, cache).unwrap());
            assert_eq!(e.main_log.records().len(), before + attempt);
            assert_eq!(
                e.main_log.records().back().unwrap(),
                b"\x05SystemServiceRegistry\0No service published for: example\0"
            );
        }
        assert_eq!(crate::stdio::captured_stderr(&e), b"");
        e.configure_android_log("guest", Some(6)).unwrap();
        assert_eq!(lookup(&mut e, ctx).unwrap(), 0);
        assert_eq!(state(&e, gates, 0).unwrap(), NOT_FOUND);
        assert_eq!(e.main_log.records().len(), before + 2);
    }

    #[test]
    fn missing_uid_propagates_after_publishing_not_found_and_releasing_the_lock() {
        let (mut e, _, _, _, _, ctx) = context_fixture();
        let (cache, gates) = fields(&mut e, ctx);
        e.bind_cached_service_index("example", 0).unwrap();
        e.register_missing_cached_service("example").unwrap();
        e.application_uid = None;
        assert!(matches!(
            lookup(&mut e, ctx),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(state(&e, gates, 0).unwrap(), NOT_FOUND);
        assert!(monitor::unlocked(&e, cache).unwrap());
        e.configure_application_uid(10_000).unwrap();
        assert_eq!(lookup(&mut e, ctx).unwrap(), 0);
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
        assert!(e.register_missing_cached_service("example").is_err());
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
