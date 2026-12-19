//! Android 16 CombinedMessageQueue/MessageQueue.java:229–232,897–956.
//! Only the first zero-timeout native wake poll and due-message selection
//! of nextLegacy. No waiting, idle handlers or dispatch.
use super::{
    assign,
    enqueue::{field, ready, reference},
    Engine, Error, Value, ATOMIC, OWNER,
};
use crate::java::{bootstrap::looper, monitor, system_clock, thread_current};

const MESSAGE: &str = "android/os/Message";
const MSG: &str = "Landroid/os/Message;";
const QUEUE: &str = "Landroid/os/MessageQueue;";
const HANDLER: &str = "Landroid/os/Handler;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid MessageQueue dequeue state".into())
}

fn flags(e: &Engine, msg: u64) -> Result<i32, Error> {
    match field(e, msg, MESSAGE, "flags", "I")? {
        Value::Int(v) if v & 1 != 0 => Ok(v),
        _ => Err(invalid()),
    }
}

// A null target at the head is a synchronization barrier. Only the
// first asynchronous message after it is a candidate for removal.
fn candidate(e: &Engine, q: u64) -> Result<(u64, u64), Error> {
    let mut msg = reference(e, q, OWNER, "mMessages", MSG)?;
    if msg == 0 || reference(e, msg, MESSAGE, "target", HANDLER)? != 0 {
        return Ok((0, msg));
    }
    for _ in 0..e.java_instances.values.len() {
        let prev = msg;
        msg = reference(e, msg, MESSAGE, "next", MSG)?;
        if msg == 0 || flags(e, msg)? & 2 != 0 {
            return Ok((prev, msg));
        }
    }
    Err(invalid())
}

fn take(e: &mut Engine, queue: u64, now: i64) -> Result<Option<u64>, Error> {
    let (prev, msg) = candidate(e, queue)?;
    if msg == 0 {
        return Ok(None);
    }
    let Value::Long(when) = field(e, msg, MESSAGE, "when", "J")? else {
        return Err(invalid());
    };
    if when > now {
        return Ok(None);
    }
    let target = reference(e, msg, MESSAGE, "target", HANDLER)?;
    if target == 0 || reference(e, target, "android/os/Handler", "mQueue", QUEUE)? != queue {
        return Err(invalid());
    }
    let asynchronous = flags(e, msg)? & 2 != 0;
    let Value::Int(count) = field(e, queue, OWNER, "mAsyncMessageCount", "I")? else {
        return Err(invalid());
    };
    let next = reference(e, msg, MESSAGE, "next", MSG)?;
    let counter = reference(e, queue, OWNER, "mMessageCount", ATOMIC)?;
    let total = e.atomic_long_value(counter)?;
    if total <= 0
        || count < i32::from(asynchronous)
        || i64::from(count) > total
        || next == msg
        || (prev != 0 && next == prev)
    {
        return Err(invalid());
    }
    if !e.atomic_long_compare_and_set(counter, total, total - 1)? {
        return Err(invalid());
    }
    if prev == 0 {
        assign(e, queue, OWNER, "mMessages", MSG, Value::Reference(next))?;
    } else {
        assign(e, prev, MESSAGE, "next", MSG, Value::Reference(next))?;
    }
    if next == 0 {
        assign(e, queue, OWNER, "mLast", MSG, Value::Reference(prev))?;
    }
    assign(e, msg, MESSAGE, "next", MSG, Value::Reference(0))?;
    if asynchronous {
        assign(
            e,
            queue,
            OWNER,
            "mAsyncMessageCount",
            "I",
            Value::Int(count - 1),
        )?;
    }
    Ok(Some(msg))
}

impl Engine {
    /// Take at most one due Message from the calling thread's unblocked
    /// legacy queue. The returned object remains in use. No handler runs,
    /// no message is recycled and the guest clock is never advanced.
    pub fn take_due_looper_message(&mut self) -> Result<Option<u64>, Error> {
        let id = self.my_looper()?;
        if id == 0 || looper::thread(self, id)? != thread_current::current(self)? {
            return Err(invalid());
        }
        let queue = reference(self, id, "android/os/Looper", "mQueue", QUEUE)?;
        ready(self, queue)?;
        if field(self, queue, OWNER, "mTid", "J")? != Value::Long(i64::from(self.current_tid)) {
            return Err(invalid());
        }
        if reference(
            self,
            queue,
            OWNER,
            "mFileDescriptorRecords",
            "Landroid/util/SparseArray;",
        )? != 0
        {
            return Err(Error::JavaLinkingUnavailable(
                "MessageQueue file descriptor callbacks".into(),
            ));
        }
        let Value::Long(ptr) = field(self, queue, OWNER, "mPtr", "J")? else {
            return Err(invalid());
        };
        self.drain_queue_wake(ptr as u64)?;
        monitor::synchronized(self, queue, |e| {
            let now = system_clock::sample_engine(e, "uptimeMillis")? as i64;
            take(e, queue, now)
        })
    }
}
