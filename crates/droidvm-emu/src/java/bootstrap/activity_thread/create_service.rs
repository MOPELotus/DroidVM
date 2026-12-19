//! Android 16 ActivityThread.java:915–932,1204–1216,2410,4005–4047,
//! 4078–4107. A direct client delivery boundary, independent of `ActiveServices`.
use super::OWNER;
use crate::java::{
    bootstrap::{
        combined_queue::enqueue::{field, reference},
        local_activity::bound_process,
        process_name, trace,
    },
    constructors::{assign, class_value::construct},
    monitor, system_clock,
    values::Value,
};
use crate::{Engine, Error};

const DATA: &str = "android/app/ActivityThread$CreateServiceData";
const BINDER: &str = "android/os/Binder";
const TOP: i32 = 2;

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid local create-service request".into())
}

impl Engine {
    /// Query an installed service by dotted binary name using the published
    /// process's own application info. No service or Binder is created.
    pub fn new_bound_service_info(&mut self, name: &str) -> Result<u64, Error> {
        let (_, app) = bound_process(self)?;
        self.new_primary_service_info(app, name, 0)
    }

    /// Explicitly inject a client-side `scheduleCreateService` call with a
    /// standalone local Binder, an installed `ServiceInfo`, null compatibility
    /// info and `PROCESS_STATE_TOP`. Returns the queued Message ID. This
    /// never approves a server request, dispatches a callback or starts an app.
    pub fn schedule_create_service(
        &mut self,
        token: u64,
        info: u64,
        compat_info: u64,
        process_state: i32,
    ) -> Result<u64, Error> {
        if !crate::jni::is_attached(self) || crate::jni::pending(self).is_some() {
            return Err(invalid());
        }
        if compat_info != 0 || process_state != TOP {
            return Err(Error::JavaLinkingUnavailable(
                "scheduleCreateService requires null compatInfo and TOP process state".into(),
            ));
        }
        self.check_local_binder(token)?;
        if self.java_instances.values[&token].class != BINDER
            || reference(self, token, BINDER, "mOwner", "Landroid/os/IInterface;")? != 0
            || reference(self, token, BINDER, "mDescriptor", "Ljava/lang/String;")? != 0
        {
            return Err(invalid());
        }
        let (caller, app) = bound_process(self)?;
        self.validate_scheduled_service_info(app, info)?;
        let at = process_name::thread(self)?;
        if reference(
            self,
            caller.thread,
            "android/app/ActivityThread$ApplicationThread",
            "this$0",
            "Landroid/app/ActivityThread;",
        )? != at
        {
            return Err(invalid());
        }
        schedule(self, at, caller.thread, token, info)
    }
}

// ActivityManager.java:1190–1199 maps TOP to jank perceptible under either
// flag combination. ART runtime.cc:321,3145–3148 starts perceptible and
// gc/heap.cc:1125–1139 skips a transition for an unchanged VM state.
fn update(e: &mut Engine, at: u64, thread: u64) -> Result<(), Error> {
    monitor::synchronized(e, thread, |e| {
        match field(e, at, OWNER, "mLastProcessState", "I")? {
            Value::Int(TOP) => Ok(()),
            Value::Int(-1) => assign(e, at, OWNER, "mLastProcessState", "I", Value::Int(TOP)),
            _ => Err(Error::JavaLinkingUnavailable(
                "activity process state transition".into(),
            )),
        }
    })
}

fn schedule(e: &mut Engine, at: u64, thread: u64, token: u64, info: u64) -> Result<u64, Error> {
    update(e, at, thread)?;
    if trace::activity_manager_enabled(e)? {
        return Err(Error::JavaLinkingUnavailable(
            "activity manager Trace.instant recording".into(),
        ));
    }
    let data = construct(e, &[DATA], |e, id, _| {
        assign(
            e,
            id,
            DATA,
            "token",
            "Landroid/os/IBinder;",
            Value::Reference(token),
        )?;
        assign(
            e,
            id,
            DATA,
            "info",
            "Landroid/content/pm/ServiceInfo;",
            Value::Reference(info),
        )
    })?;
    let handler = reference(e, at, OWNER, "mH", "Landroid/app/ActivityThread$H;")?;
    if reference(
        e,
        handler,
        "android/app/ActivityThread$H",
        "this$0",
        "Landroid/app/ActivityThread;",
    )? != at
        || reference(
            e,
            handler,
            "android/os/Handler",
            "mLooper",
            "Landroid/os/Looper;",
        )? != reference(e, at, OWNER, "mLooper", "Landroid/os/Looper;")?
        || field(e, handler, "android/os/Handler", "mAsynchronous", "Z")? != Value::Boolean(false)
    {
        return Err(invalid());
    }
    let now = system_clock::sample_engine(e, "uptimeMillis")? as i64;
    e.enqueue_handler_message_at(handler, 114, 0, 0, data, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{java::bootstrap::new_default, jni, QueueBuild};
    use std::time::Duration;

    #[test]
    fn message_114_preserves_the_client_objects_on_the_activity_thread_handler() {
        const MESSAGE: &str = "android/os/Message";
        let mut e = Engine::new().unwrap();
        e.configure_clock(Duration::from_secs(123), Duration::from_millis(42))
            .unwrap();
        jni::start_main(&mut e).unwrap();
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
        e.configure_message_queue_tail_tracking(true).unwrap();
        e.configure_perfetto_sdk_tracing_v2(false).unwrap();
        e.configure_activity_manager_trace_enabled(false).unwrap();
        e.configure_debug_store_enabled(false).unwrap();
        e.configure_hardware_timeout(None).unwrap();
        e.prepare_main_looper().unwrap();
        let at = e.new_detached_activity_thread().unwrap();
        let client = reference(
            &e,
            at,
            OWNER,
            "mAppThread",
            "Landroid/app/ActivityThread$ApplicationThread;",
        )
        .unwrap();
        let handler = reference(&e, at, OWNER, "mH", "Landroid/app/ActivityThread$H;").unwrap();
        let token = e.new_local_binder(0).unwrap();
        let info = new_default(
            &mut e,
            "android/content/pm/ServiceInfo",
            "Landroid/content/pm/ServiceInfo;",
        )
        .unwrap();
        assert_eq!(
            field(&e, at, OWNER, "mLastProcessState", "I").unwrap(),
            Value::Int(-1)
        );
        let id = schedule(&mut e, at, client, token, info).unwrap();
        assert_eq!(
            field(&e, at, OWNER, "mLastProcessState", "I").unwrap(),
            Value::Int(TOP)
        );
        assert_eq!(e.take_due_looper_message().unwrap(), Some(id));
        for (name, value) in [("what", 114), ("arg1", 0), ("arg2", 0), ("flags", 1)] {
            assert_eq!(
                field(&e, id, MESSAGE, name, "I").unwrap(),
                Value::Int(value)
            );
        }
        assert_eq!(
            field(&e, id, MESSAGE, "when", "J").unwrap(),
            Value::Long(42)
        );
        assert_eq!(
            reference(&e, id, MESSAGE, "target", "Landroid/os/Handler;").unwrap(),
            handler
        );
        let data = reference(&e, id, MESSAGE, "obj", "Ljava/lang/Object;").unwrap();
        for (name, ty, id) in [
            ("token", "Landroid/os/IBinder;", token),
            ("info", "Landroid/content/pm/ServiceInfo;", info),
            ("compatInfo", "Landroid/content/res/CompatibilityInfo;", 0),
            ("intent", "Landroid/content/Intent;", 0),
        ] {
            assert_eq!(reference(&e, data, DATA, name, ty).unwrap(), id);
        }
        assert_eq!(e.take_due_looper_message().unwrap(), None);
    }
}
