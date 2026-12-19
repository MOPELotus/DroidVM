//! Android 16 Handler.java:438–489,510–542,560–561,646–709,731–762,
//! 782–791,980–992. Post and empty-message helpers obtain before reading uptime.
use super::{assign, classes, Engine, Error, Value, OWNER};
use crate::java::{
    assignability,
    bootstrap::{combined_queue::enqueue, message},
    bytecode::Register,
    system_clock,
};
use droidvm_apk::dex::Method;
const MESSAGE: &str = "android/os/Message";
const MSG: &str = "Landroid/os/Message;";
const RUN: &str = "Ljava/lang/Runnable;";
const OBJECT: &str = "Ljava/lang/Object;";
pub(in crate::java) const AT: &str = "(Landroid/os/Message;J)Z";
pub(in crate::java) const METHODS: &[(&str, &str)] = &[
    ("post", "(Ljava/lang/Runnable;)Z"),
    ("postAtTime", "(Ljava/lang/Runnable;J)Z"),
    ("postAtTime", "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z"),
    ("postDelayed", "(Ljava/lang/Runnable;J)Z"),
    ("postDelayed", "(Ljava/lang/Runnable;Ljava/lang/Object;J)Z"),
    ("postAtFrontOfQueue", "(Ljava/lang/Runnable;)Z"),
    ("sendMessage", "(Landroid/os/Message;)Z"),
    ("sendMessageDelayed", AT),
    ("sendMessageAtTime", AT),
    ("sendMessageAtFrontOfQueue", "(Landroid/os/Message;)Z"),
    ("sendEmptyMessage", "(I)Z"),
    ("sendEmptyMessageDelayed", "(IJ)Z"),
    ("sendEmptyMessageAtTime", "(IJ)Z"),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .iter()
        .filter(move |_| owner == OWNER)
        .map(|&(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: if name == "sendMessageAtTime" { 1 } else { 0x11 },
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Handler send arguments".into())
}

fn reference(e: &mut Engine, arg: Register, ty: &str) -> Result<u64, Error> {
    let id = match arg {
        Register::Reference(id) => id,
        Register::Word(0) => 0,
        _ => return Err(invalid()),
    };
    if !assignability::reference(e, id, ty)? {
        return Err(invalid());
    }
    Ok(id)
}

fn obtain(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, MESSAGE, e.current_tid)?;
    message::obtain(e, None)
}

pub(in crate::java) fn prepare(
    e: &mut Engine,
    name: &str,
    args: &[Register],
) -> Result<(u64, i64), Error> {
    let (&first, rest) = args.split_first().ok_or_else(invalid)?;
    let (token, time) = match rest {
        [] => (None, 0),
        [Register::Word(low), Register::Word(high)] => {
            (None, (u64::from(*high) << 32 | u64::from(*low)) as i64)
        }
        [obj, Register::Word(low), Register::Word(high)] if name.starts_with("post") => (
            Some(reference(e, *obj, OBJECT)?),
            (u64::from(*high) << 32 | u64::from(*low)) as i64,
        ),
        _ => return Err(invalid()),
    };
    let msg = if name.starts_with("post") {
        let callback = reference(e, first, RUN)?;
        let msg = obtain(e)?;
        if let Some(token) = token {
            assign(e, msg, MESSAGE, "obj", OBJECT, Value::Reference(token))?;
        }
        assign(e, msg, MESSAGE, "callback", RUN, Value::Reference(callback))?;
        msg
    } else if name.starts_with("sendEmpty") {
        let Register::Word(what) = first else {
            return Err(invalid());
        };
        let msg = obtain(e)?;
        assign(e, msg, MESSAGE, "what", "I", Value::Int(what as i32))?;
        msg
    } else {
        reference(e, first, MSG)?
    };
    let when = if name.ends_with("AtTime") || name.ends_with("AtFrontOfQueue") {
        time
    } else {
        classes::initialize_engine(e, "android/os/SystemClock", e.current_tid)?;
        let now = system_clock::sample_engine(e, "uptimeMillis")? as i64;
        now.wrapping_add(time.max(0))
    };
    Ok((msg, when))
}

pub(in crate::java) fn deliver(
    e: &mut Engine,
    handler: u64,
    msg: u64,
    when: i64,
) -> Result<(), Error> {
    enqueue::send_existing(e, handler, msg, when)
}
