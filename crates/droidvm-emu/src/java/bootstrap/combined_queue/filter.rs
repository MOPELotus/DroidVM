//! Android 16 CombinedMessageQueue/MessageQueue.java:229–232,1528–1549,
//! 1614–1636,1680–1734,1800–1855,1949–2003. The public Handler methods
//! compare references directly, including when two strings have equal contents.
use super::{
    assign,
    enqueue::{field, ready, reference},
    Engine, Error, Value, ATOMIC, OWNER,
};
use crate::java::{bootstrap::message, monitor};

const MESSAGE: &str = "android/os/Message";
const MSG: &str = "Landroid/os/Message;";

pub(in crate::java::bootstrap) enum Criterion {
    What(i32),
    Callback(u64),
    Any,
}

impl Criterion {
    fn matches(&self, e: &Engine, msg: u64, handler: u64, token: u64) -> Result<bool, Error> {
        if reference(e, msg, MESSAGE, "target", "Landroid/os/Handler;")? != handler {
            return Ok(false);
        }
        let matches = match self {
            Self::What(what) => field(e, msg, MESSAGE, "what", "I")? == Value::Int(*what),
            Self::Callback(r) => {
                reference(e, msg, MESSAGE, "callback", "Ljava/lang/Runnable;")? == *r
            }
            Self::Any => true,
        };
        Ok(matches
            && (token == 0 || reference(e, msg, MESSAGE, "obj", "Ljava/lang/Object;")? == token))
    }
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid MessageQueue filter state".into())
}

fn remove(e: &mut Engine, queue: u64, prev: u64, msg: u64, next: u64) -> Result<(), Error> {
    let Value::Int(flags) = field(e, msg, MESSAGE, "flags", "I")? else {
        return Err(invalid());
    };
    let Value::Int(count) = field(e, queue, OWNER, "mAsyncMessageCount", "I")? else {
        return Err(invalid());
    };
    let counter = reference(e, queue, OWNER, "mMessageCount", ATOMIC)?;
    let total = e.atomic_long_value(counter)?;
    let asynchronous = flags & 2 != 0;
    if flags & 1 == 0
        || total <= 0
        || count < i32::from(asynchronous)
        || i64::from(count) > total
        || next == msg
        || (prev != 0 && prev == next)
    {
        return Err(invalid());
    }
    if prev == 0 {
        assign(e, queue, OWNER, "mMessages", MSG, Value::Reference(next))?;
    }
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
    message::recycle_unchecked(e, msg)?;
    if !e.atomic_long_compare_and_set(counter, total, total - 1)? {
        return Err(invalid());
    }
    if prev != 0 {
        assign(e, prev, MESSAGE, "next", MSG, Value::Reference(next))?;
    }
    if next == 0 {
        assign(e, queue, OWNER, "mLast", MSG, Value::Reference(prev))?;
    }
    Ok(())
}

pub(in crate::java::bootstrap) fn apply(
    e: &mut Engine,
    handler: u64,
    criterion: &Criterion,
    token: u64,
    delete: bool,
) -> Result<bool, Error> {
    // Only the removal overload rejects a null Runnable. A lookup with
    // null matches ordinary messages whose callback field is null.
    if delete && matches!(criterion, Criterion::Callback(0)) {
        return Ok(false);
    }
    let queue = reference(
        e,
        handler,
        "android/os/Handler",
        "mQueue",
        "Landroid/os/MessageQueue;",
    )?;
    ready(e, queue)?;
    monitor::synchronized(e, queue, |e| {
        let mut prev = 0;
        let mut msg = reference(e, queue, OWNER, "mMessages", MSG)?;
        let mut found = false;
        for _ in 0..=e.java_instances.values.len() {
            if msg == 0 {
                return Ok(found);
            }
            let next = reference(e, msg, MESSAGE, "next", MSG)?;
            if criterion.matches(e, msg, handler, token)? {
                if !delete {
                    return Ok(true);
                }
                remove(e, queue, prev, msg, next)?;
                found = true;
            } else {
                prev = msg;
            }
            msg = next;
        }
        Err(invalid())
    })
}
