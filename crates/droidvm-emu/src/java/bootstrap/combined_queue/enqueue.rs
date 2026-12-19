//! Android 16 Handler.java:782–791, CombinedMessageQueue/MessageQueue.java:
//! 234–256,1284–1402. Timed sends on an unblocked legacy queue.
mod in_use;
use super::{assign, Engine, Error, Value, ATOMIC, OWNER};
use crate::java::{
    bootstrap::{message, perfetto, work_source},
    classes,
    instances::Construction,
    monitor, thread_current,
};
use crate::{QueueBuild, QueueMode};

const MESSAGE: &str = "android/os/Message";
const MSG: &str = "Landroid/os/Message;";
const STRING: &str = "Ljava/lang/String;";

impl Engine {
    /// Bind the guest build flag `android.os.Flags.messageQueueTailTracking`.
    pub fn configure_message_queue_tail_tracking(&mut self, enabled: bool) -> Result<(), Error> {
        if self.queue_tail_tracking.is_some() {
            return Err(Error::DeviceProfile(
                "messageQueueTailTracking already bound".into(),
            ));
        }
        self.queue_tail_tracking = Some(enabled);
        Ok(())
    }
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid MessageQueue enqueue state".into())
}

pub(in crate::java::bootstrap) fn field(
    e: &Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete && v.constructed_owners.contains(owner)
        })
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(format!("{owner}.{name}:{ty}")))
}

pub(in crate::java::bootstrap) fn reference(
    e: &Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<u64, Error> {
    let Value::Reference(value) = field(e, id, owner, name, ty)? else {
        return Err(invalid());
    };
    Ok(value)
}

fn position(e: &Engine, queue: u64, when: i64, track: bool) -> Result<(u64, u64), Error> {
    let head = reference(e, queue, OWNER, "mMessages", MSG)?;
    let time = |id| match field(e, id, MESSAGE, "when", "J")? {
        Value::Long(v) => Ok(v),
        _ => Err(invalid()),
    };
    if head == 0 || when == 0 || when < time(head)? {
        return Ok((0, head));
    }
    if track {
        let last = reference(e, queue, OWNER, "mLast", MSG)?;
        if when >= time(last)? {
            return Ok((last, 0));
        }
    }
    let mut previous = head;
    for _ in 0..e.java_instances.values.len() {
        let next = reference(e, previous, MESSAGE, "next", MSG)?;
        if next == 0 || when < time(next)? {
            return Ok((previous, next));
        }
        previous = next;
    }
    Err(invalid())
}

fn link(
    e: &mut Engine,
    queue: u64,
    msg: u64,
    track: bool,
    (previous, next): (u64, u64),
) -> Result<(), Error> {
    assign(e, msg, MESSAGE, "next", MSG, Value::Reference(next))?;
    let value = Value::Reference(msg);
    if previous == 0 {
        assign(e, queue, OWNER, "mMessages", MSG, value.clone())?;
    } else {
        assign(e, previous, MESSAGE, "next", MSG, value.clone())?;
        if !track {
            return assign(e, queue, OWNER, "mLast", MSG, Value::Reference(0));
        }
    }
    if next == 0 {
        assign(e, queue, OWNER, "mLast", MSG, value)?;
    }
    Ok(())
}

fn trace_count(e: &mut Engine, queue: u64, msg: u64) -> Result<(), Error> {
    let counter = reference(e, queue, OWNER, "mMessageCount", ATOMIC)?;
    let count = e.atomic_long_value(counter)?;
    let peer = thread_current::current(e)?;
    let name = reference(e, peer, "java/lang/Thread", "name", STRING)?;
    let event = reference(e, msg, MESSAGE, "mEventId", ATOMIC)?;
    let old = e.atomic_long_value(event)?;
    let flow = i64::from(perfetto::next_queue_flow(e)?);
    if !e.atomic_long_compare_and_set(counter, count, count.wrapping_add(1))?
        || !e.atomic_long_compare_and_set(event, old, flow)?
    {
        return Err(invalid());
    }
    assign(
        e,
        msg,
        MESSAGE,
        "mSendingThreadName",
        STRING,
        Value::Reference(name),
    )
}

pub(super) fn ready(e: &Engine, queue: u64) -> Result<(), Error> {
    if !matches!(e.queue_build(), Some(QueueBuild::Combined { .. }))
        || e.queue_mode() != Some(QueueMode::Legacy)
    {
        return Err(Error::JavaLinkingUnavailable(
            "operation requires a combined legacy MessageQueue".into(),
        ));
    }
    for name in ["mUseConcurrent", "mQuitting", "mBlocked"] {
        if field(e, queue, OWNER, name, "Z")? != Value::Boolean(false) {
            return Err(Error::JavaLinkingUnavailable(format!(
                "MessageQueue operation with {name}"
            )));
        }
    }
    Ok(())
}

// Choreographer sends explicitly asynchronous messages even if the
// receiving handler itself was constructed synchronous.
pub(in crate::java::bootstrap) fn send_async(
    e: &mut Engine,
    handler: u64,
    what: i32,
    arg: i32,
    obj: u64,
    when: i64,
) -> Result<(), Error> {
    send(e, handler, what, [arg, 0], obj, when, true).map(|_| ())
}

impl Engine {
    /// Obtain and enqueue a fresh or pooled framework Message at guest uptime
    /// on a prepared Handler. Return its in-use guest ID without dispatching.
    pub fn enqueue_handler_message_at(
        &mut self,
        handler: u64,
        what: i32,
        arg1: i32,
        arg2: i32,
        object: u64,
        uptime_ms: i64,
    ) -> Result<u64, Error> {
        send(self, handler, what, [arg1, arg2], object, uptime_ms, false)
    }
}

fn send(
    e: &mut Engine,
    handler: u64,
    what: i32,
    args: [i32; 2],
    obj: u64,
    when: i64,
    force_async: bool,
) -> Result<u64, Error> {
    let target = Target::read(e, handler)?;
    classes::initialize_engine(e, MESSAGE, e.current_tid)?;
    let msg = message::obtain(e, Some((handler, what, obj)))?;
    assign(e, msg, MESSAGE, "arg1", "I", Value::Int(args[0]))?;
    assign(e, msg, MESSAGE, "arg2", "I", Value::Int(args[1]))?;
    target.enqueue(e, msg, when, force_async)
}

pub(in crate::java::bootstrap) fn send_existing(
    e: &mut Engine,
    handler: u64,
    msg: u64,
    when: i64,
) -> Result<(), Error> {
    let target = Target::read(e, handler)?;
    if msg == 0 {
        let text="Attempt to write to field 'android.os.Handler android.os.Message.target' on a null object reference";
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::null_with_message(e, text)?,
        });
    }
    assign(
        e,
        msg,
        MESSAGE,
        "target",
        "Landroid/os/Handler;",
        Value::Reference(handler),
    )?;
    target.enqueue(e, msg, when, false).map(|_| ())
}

struct Target {
    queue: u64,
    asynchronous: bool,
    track: bool,
}

impl Target {
    fn read(e: &Engine, handler: u64) -> Result<Self, Error> {
        const HANDLER: &str = "android/os/Handler";
        let Value::Boolean(handler_async) = field(e, handler, HANDLER, "mAsynchronous", "Z")?
        else {
            return Err(invalid());
        };

        let queue = reference(
            e,
            handler,
            "android/os/Handler",
            "mQueue",
            "Landroid/os/MessageQueue;",
        )?;
        ready(e, queue)?;
        let track = e
            .queue_tail_tracking
            .ok_or_else(|| Error::DeviceProfile("missing messageQueueTailTracking".into()))?;
        // incAndTraceMessageCount evaluates the delay even with tracing disabled.
        crate::java::system_clock::sample_engine(e, "uptimeMillis")?;

        Ok(Self {
            queue,
            asynchronous: handler_async,
            track,
        })
    }

    fn enqueue(self, e: &mut Engine, msg: u64, when: i64, force_async: bool) -> Result<u64, Error> {
        let Self {
            queue,
            asynchronous,
            track,
        } = self;
        let uid = work_source::uid(e)?;
        assign(e, msg, MESSAGE, "workSourceUid", "I", Value::Int(uid))?;
        let Value::Int(mut flags) = field(e, msg, MESSAGE, "flags", "I")? else {
            return Err(invalid());
        };
        if force_async || asynchronous {
            flags |= 2;
            assign(e, msg, MESSAGE, "flags", "I", Value::Int(flags))?;
        }
        monitor::synchronized(e, queue, |e| {
            if flags & 1 != 0 {
                return Err(in_use::error(e, msg)?);
            }
            let Value::Int(count) = field(e, queue, OWNER, "mAsyncMessageCount", "I")? else {
                return Err(invalid());
            };
            let at = position(e, queue, when, track)?;
            assign(e, msg, MESSAGE, "flags", "I", Value::Int(flags | 1))?;
            assign(e, msg, MESSAGE, "when", "J", Value::Long(when))?;
            trace_count(e, queue, msg)?;
            link(e, queue, msg, track, at)?;
            if flags & 2 != 0 {
                assign(
                    e,
                    queue,
                    OWNER,
                    "mAsyncMessageCount",
                    "I",
                    Value::Int(count.wrapping_add(1)),
                )?;
            }
            Ok(msg)
        })
    }
}
