//! Android 16 Looper.java:194–305,315–370. A host turn enters and leaves
//! a loop without blocking, advancing time, or draining additional messages.
use super::{read, Engine, Error, OWNER};
use crate::java::{
    bootstrap::{
        binder,
        combined_queue::enqueue::{field, reference},
        message,
        perfetto::Tracing,
        work_source,
    },
    bytecode::system_properties,
    constructors::assign,
    thread_current,
    values::Value,
};

const MSG: &str = "android/os/Message";

fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("Looper dispatch requires {reason}"))
}

fn preflight(e: &mut Engine, looper: u64) -> Result<(), Error> {
    if looper == 0 || super::thread(e, looper)? != thread_current::current(e)? {
        return Err(unsupported("the current thread's prepared Looper"));
    }
    if field(e, looper, OWNER, "mInLoop", "Z")? != Value::Boolean(false) {
        return Err(unsupported("non-reentrant execution"));
    }
    if read(e, "sObserver", "Landroid/os/Looper$Observer;")? != 0
        || reference(e, looper, OWNER, "mLogging", "Landroid/util/Printer;")? != 0
    {
        return Err(unsupported("observer or Printer callbacks"));
    }
    if !matches!(e.java_methods.perfetto, Some(Tracing::Disabled { .. }))
        || field(e, looper, OWNER, "mTraceTag", "J")? != Value::Long(0)
    {
        return Err(unsupported("disabled tracing"));
    }
    for name in ["mSlowDispatchThresholdMs", "mSlowDeliveryThresholdMs"] {
        if !matches!(field(e,looper,OWNER,name,"J")?,Value::Long(v) if v<=0) {
            return Err(unsupported("slow message logging"));
        }
    }
    let uid = e
        .application_uid
        .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
    let peer = thread_current::current(e)?;
    let name = reference(e, peer, "java/lang/Thread", "name", "Ljava/lang/String;")?;
    let name = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| Error::InvalidJavaString("Looper thread name".into()))?;
    let main = e.main_looper()? == looper;
    let override_set = |key: &str| {
        e.properties
            .text(key)
            .and_then(system_properties::integer)
            .is_some_and(|v| v >= 0)
    };
    if main && override_set("log.looper.any.main.slow")
        || override_set(&format!("log.looper.{uid}.any.slow"))
        || override_set(&format!("log.looper.{uid}.{name}.slow"))
    {
        return Err(unsupported("slow message override logging"));
    }
    Ok(())
}

fn dispatch(e: &mut Engine, looper: u64) -> Result<bool, Error> {
    binder::clear_calling_identity(e)?;
    let identity = binder::clear_calling_identity(e)?;
    assign(
        e,
        looper,
        OWNER,
        "mSlowDeliveryDetected",
        "Z",
        Value::Boolean(false),
    )?;
    let Some(msg) = e.take_due_looper_message()? else {
        return Ok(false);
    };
    let event = reference(
        e,
        msg,
        MSG,
        "mEventId",
        "Ljava/util/concurrent/atomic/AtomicLong;",
    )?;
    e.atomic_long_value(event)?;
    let target = reference(e, msg, MSG, "target", "Landroid/os/Handler;")?;
    let Value::Int(uid) = field(e, msg, MSG, "workSourceUid", "I")? else {
        return Err(Error::InvalidJavaField("workSourceUid".into()));
    };
    let old = work_source::uid(e)?;
    work_source::restore(e, uid)?;
    let result = crate::java::dispatch_message(e, target, msg);
    work_source::restore(e, old)?;
    result?;
    if binder::clear_calling_identity(e)? != identity {
        return Err(unsupported("Log.wtf for changed Binder identity"));
    }
    message::recycle_unchecked(e, msg)?;
    Ok(true)
}

impl Engine {
    /// Dispatch and recycle at most one due message on the calling thread.
    /// Returns false when no message is due. Guest time stays unchanged.
    ///
    /// # Errors
    /// Returns configuration and queue errors or the handler's failure.
    /// A throwing handler leaves its message out of the recycle pool.
    pub fn dispatch_one_due_message(&mut self) -> Result<bool, Error> {
        self.require_idle_execution()?;
        self.java_methods.check_thread_switch()?;
        let id = self.my_looper()?;
        preflight(self, id)?;
        assign(self, id, OWNER, "mInLoop", "Z", Value::Boolean(true))?;
        let result = dispatch(self, id);
        assign(self, id, OWNER, "mInLoop", "Z", Value::Boolean(false))?;
        result
    }
}
