//! Android 16 Choreographer.java:582–604,672–695,842–872,1227–1240,
//! 1557–1563,1613–1633. Only post callbacks, never deliver a synthetic frame.
use super::{
    construct, invalid, read, Engine, Error, MemberReference, Method, Operand, Register, Returned,
    OWNER, TY,
};
use crate::java::{
    arrays, assignability,
    bootstrap::combined_queue::enqueue::{field, reference, send_async},
    classes,
    constructors::{assign, throwable},
    instances::Construction,
    linking::{virtual_method, Dispatch},
    monitor, system_clock,
    values::Value,
};

const CALLBACK: &str = "Landroid/view/Choreographer$FrameCallback;";
const RECORD: &str = "android/view/Choreographer$CallbackRecord";
const RECORD_T: &str = "Landroid/view/Choreographer$CallbackRecord;";
const QUEUE: &str = "android/view/Choreographer$CallbackQueue";
const QUEUES: &str = "[Landroid/view/Choreographer$CallbackQueue;";
const HANDLER: &str = "Landroid/view/Choreographer$FrameHandler;";
const OBJECT: &str = "Ljava/lang/Object;";
const ANIMATION: i32 = 1;
const METHODS: [(&str, &str); 2] = [
    (
        "postFrameCallback",
        "(Landroid/view/Choreographer$FrameCallback;)V",
    ),
    (
        "postFrameCallbackDelayed",
        "(Landroid/view/Choreographer$FrameCallback;J)V",
    ),
];

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.access_flags == 17
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if target.owner != TY || !declared(e, OWNER, &target.name, &target.descriptor)? {
        return Ok(None);
    }
    let (owner, _) = virtual_method(e, OWNER, target, id, Dispatch::Virtual)?;
    if owner != OWNER
        || !e
            .java_instances
            .values
            .get(&id)
            .is_some_and(|o| o.class == OWNER && o.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let (arg, delay) = match (target.name.as_str(), args) {
        ("postFrameCallback", [cb]) => (cb, 0),
        ("postFrameCallbackDelayed", [cb, Register::Word(lo), Register::Word(hi)]) => {
            (cb, (i64::from(*hi) << 32) | i64::from(*lo))
        }
        _ => return Err(invalid()),
    };
    let action = match arg {
        Register::Reference(0) | Register::Word(0) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::construct_native(
                    e,
                    "java/lang/IllegalArgumentException",
                    throwable::Message::Text("callback must not be null"),
                )?,
            })
        }
        Register::Reference(action) if assignability::reference(e, *action, CALLBACK)? => *action,
        _ => return Err(invalid()),
    };
    post_internal(e, id, action, delay)?;
    Ok(Some(Returned::Void))
}

pub(super) fn post_internal(e: &mut Engine, id: u64, action: u64, delay: i64) -> Result<(), Error> {
    let lock = reference(e, id, OWNER, "mLock", OBJECT)?;
    monitor::synchronized(e, lock, |e| post(e, id, action, delay))
}

fn schedule(e: &mut Engine, id: u64, action: u64, now: i64, due: i64) -> Result<(), Error> {
    let handler = reference(e, id, OWNER, "mHandler", HANDLER)?;
    if due > now {
        return send_async(e, handler, 2, ANIMATION, action, due);
    }
    if field(e, id, OWNER, "mFrameScheduled", "Z")? == Value::Boolean(true) {
        return Ok(());
    }
    if read(e, "USE_VSYNC", "Z", 3)? != Operand::Word(0) {
        return Err(Error::JavaLinkingUnavailable(
            "Choreographer requires DisplayEventReceiver for vsync".into(),
        ));
    }
    let Value::Long(last) = field(e, id, OWNER, "mLastFrameTimeNanos", "J")? else {
        return Err(invalid());
    };
    let Operand::Wide(delay) = read(e, "sFrameDelay", "J", 1)? else {
        return Err(invalid());
    };
    let next = now.max((last / 1_000_000).wrapping_add(delay as i64));
    send_async(e, handler, 0, 0, 0, next)?;
    assign(e, id, OWNER, "mFrameScheduled", "Z", Value::Boolean(true))
}

fn position(e: &Engine, queue: u64, due: i64) -> Result<(u64, u64), Error> {
    let mut current = reference(e, queue, QUEUE, "mHead", RECORD_T)?;
    let mut prior = 0;
    for _ in 0..e.java_instances.values.len() {
        if current == 0 {
            return Ok((prior, 0));
        }
        let Value::Long(when) = field(e, current, RECORD, "dueTime", "J")? else {
            return Err(invalid());
        };
        if due < when {
            return Ok((prior, current));
        }
        prior = current;
        current = reference(e, prior, RECORD, "next", RECORD_T)?;
    }
    Err(invalid())
}

fn post(e: &mut Engine, id: u64, action: u64, delay: i64) -> Result<(), Error> {
    if e.guest_clock.is_none() {
        return Err(Error::Clock("missing Choreographer guest clock".into()));
    }
    classes::initialize_engine(e, system_clock::OWNER, e.current_tid)?;
    let now = system_clock::sample_engine(e, "uptimeMillis")? as i64;
    let due = now.wrapping_add(delay);
    let queues = reference(e, id, OWNER, "mCallbackQueues", QUEUES)?;
    let queue = arrays::get_reference(e, queues, ANIMATION)?;
    let (prior, next) = position(e, queue, due)?;
    let Operand::Reference(token) = read(e, "FRAME_CALLBACK_TOKEN", OBJECT, 2)? else {
        return Err(invalid());
    };
    let pool = reference(e, id, OWNER, "mCallbackPool", RECORD_T)?;
    let (record, rest) = if pool == 0 {
        (construct(e, &[RECORD], |_, _, _| Ok(()))?, 0)
    } else {
        (pool, reference(e, pool, RECORD, "next", RECORD_T)?)
    };
    // Under mLock, delay publishing the list change until the VM confirms
    // the scheduling backend can accept the message. No callback runs here.
    schedule(e, id, action, now, due)?;
    if pool != 0 {
        assign(
            e,
            id,
            OWNER,
            "mCallbackPool",
            RECORD_T,
            Value::Reference(rest),
        )?;
    }
    assign(e, record, RECORD, "dueTime", "J", Value::Long(due))?;
    assign(
        e,
        record,
        RECORD,
        "action",
        OBJECT,
        Value::Reference(action),
    )?;
    assign(e, record, RECORD, "token", OBJECT, Value::Reference(token))?;
    assign(e, record, RECORD, "next", RECORD_T, Value::Reference(next))?;
    if prior == 0 {
        assign(e, queue, QUEUE, "mHead", RECORD_T, Value::Reference(record))
    } else {
        assign(e, prior, RECORD, "next", RECORD_T, Value::Reference(record))
    }
}
