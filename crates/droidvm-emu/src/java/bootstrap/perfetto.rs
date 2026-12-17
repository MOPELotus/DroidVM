//! Android 16 MessageQueue.java:234–256, PerfettoTrace.java:47–54,
//! 164–165,234–237,268–271,313–315. With the SDK flag off the category
//! check short-circuits and the disabled builder emits nothing
//! (PerfettoTrackEventExtra.java:207–210,624–629). Only the process-wide
//! flow counter is observable on this queue path. No Category object or
//! native pointers (PerfettoTrace.java:100–108) are exposed.
use crate::java::atomic;
use crate::{Engine, Error};

#[derive(Clone, Copy, Debug)]
pub(in crate::java) enum Tracing {
    Enabled,
    Disabled { counter: Option<u64> },
}

impl Engine {
    /// Bind the read-only Android build flag independently of app trace tags.
    pub fn configure_perfetto_sdk_tracing_v2(&mut self, enabled: bool) -> Result<(), Error> {
        if self.java_methods.perfetto.is_some() {
            return Err(Error::DeviceProfile(
                "perfettoSdkTracingV2 already bound".into(),
            ));
        }
        self.java_methods.perfetto = Some(if enabled {
            Tracing::Enabled
        } else {
            Tracing::Disabled { counter: None }
        });
        Ok(())
    }

    /// Allocate a process flow ID on the disabled SDK tracing path.
    pub fn next_perfetto_flow_id(&mut self) -> Result<i32, Error> {
        next_queue_flow(self)
    }
}

pub(in crate::java) fn next_queue_flow(e: &mut Engine) -> Result<i32, Error> {
    let counter = match e.java_methods.perfetto {
        None => {
            return Err(Error::JavaLinkingUnavailable(
                "unbound android.os.Flags.perfettoSdkTracingV2".into(),
            ))
        }
        Some(Tracing::Enabled) => {
            return Err(Error::JavaLinkingUnavailable(
                "enabled Perfetto SDK queue tracing requires native category support".into(),
            ))
        }
        Some(Tracing::Disabled { counter: Some(id) }) => id,
        Some(Tracing::Disabled { counter: None }) => {
            let id = super::new_default(
                e,
                "android/os/PerfettoTrace",
                "Ljava/util/concurrent/atomic/AtomicInteger;",
            )?;
            e.java_methods.perfetto = Some(Tracing::Disabled { counter: Some(id) });
            id
        }
    };
    // Android 16 AtomicInteger.java:244–248. incrementAndGet returns the
    // updated value, including signed overflow, from one VarHandle update.
    Ok(atomic::get_and_add(e, counter, 1)?.wrapping_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn engine() -> Engine {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e
    }
    #[test]
    fn missing_and_enabled_flags_fail_without_allocating_a_counter() {
        let mut e = engine();
        e.configure_app_trace_enabled(false).unwrap();
        let before = e.java_instances.values.len();
        assert!(
            matches!(next_queue_flow(&mut e), Err(Error::JavaLinkingUnavailable(message)) if message.contains("unbound"))
        );
        e.configure_perfetto_sdk_tracing_v2(true).unwrap();
        assert!(
            matches!(next_queue_flow(&mut e), Err(Error::JavaLinkingUnavailable(message)) if message.contains("enabled"))
        );
        assert!(e.configure_perfetto_sdk_tracing_v2(false).is_err());
        assert_eq!(e.java_instances.values.len(), before);
    }
    #[test]
    fn disabled_queues_share_real_atomic_counter_with_signed_wrap_and_process_isolation() {
        let mut e = engine();
        e.configure_perfetto_sdk_tracing_v2(false).unwrap();
        assert_eq!(next_queue_flow(&mut e).unwrap(), 1);
        assert!(e.configure_perfetto_sdk_tracing_v2(false).is_err());
        assert_eq!(e.next_perfetto_flow_id().unwrap(), 2);
        let Some(Tracing::Disabled { counter: Some(id) }) = e.java_methods.perfetto else {
            panic!()
        };
        assert_eq!(
            atomic::access(&mut e, atomic::INTEGER, id, None).unwrap(),
            Some(2)
        );
        atomic::access(&mut e, atomic::INTEGER, id, Some(i32::MAX as u32)).unwrap();
        assert_eq!(next_queue_flow(&mut e).unwrap(), i32::MIN);
        let mut other = engine();
        other.configure_perfetto_sdk_tracing_v2(false).unwrap();
        assert_eq!(next_queue_flow(&mut other).unwrap(), 1);
        assert_eq!(next_queue_flow(&mut e).unwrap(), i32::MIN + 1);
    }
}
