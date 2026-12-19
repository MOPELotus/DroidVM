//! Android 16 CombinedMessageQueue/MessageQueue.java:1284–1288,
//! Message.java:558–600 and TimeUtils.java:250–327.
use super::{field, invalid, reference, Engine, Error, Value, MESSAGE};
use crate::java::constructors::throwable;
use std::fmt::Write;

fn duration(delta: i64) -> Result<String, Error> {
    if delta == 0 {
        return Ok("0".into());
    }
    let absolute = delta
        .checked_abs()
        .ok_or_else(|| Error::JavaLinkingUnavailable("TimeUtils Long.MIN_VALUE".into()))?;
    let mut text = String::from(if delta > 0 { "+" } else { "-" });
    let mut seconds = i32::try_from(absolute / 1000).unwrap_or(i32::MAX);
    for (scale, unit) in [(86400, 'd'), (3600, 'h'), (60, 'm'), (1, 's')] {
        let n = seconds / scale;
        seconds %= scale;
        if n != 0 || text.len() > 1 {
            write!(text, "{n}{unit}").unwrap();
        }
    }
    write!(text, "{}ms", absolute % 1000).unwrap();
    Ok(text)
}

pub(super) fn error(e: &mut Engine, msg: u64) -> Result<Error, Error> {
    let now = crate::java::system_clock::sample_engine(e, "uptimeMillis")? as i64;
    let Value::Long(when) = field(e, msg, MESSAGE, "when", "J")? else {
        return Err(invalid());
    };
    let mut description = format!("{{ when={}", duration(when.wrapping_sub(now))?);
    let callback = reference(e, msg, MESSAGE, "callback", "Ljava/lang/Runnable;")?;
    let class = |id| {
        e.java_instances
            .values
            .get(&id)
            .map(|v| v.class.replace('/', "."))
            .ok_or_else(invalid)
    };
    if callback != 0 {
        write!(description, " callback={}", class(callback)?).unwrap();
    }
    for key in ["what", "arg1", "arg2"] {
        let Value::Int(n) = field(e, msg, MESSAGE, key, "I")? else {
            return Err(invalid());
        };
        if (key == "what" && callback == 0) || (key != "what" && n != 0) {
            write!(description, " {key}={n}").unwrap();
        }
    }
    let mut units = description.encode_utf16().collect::<Vec<_>>();
    let obj = reference(e, msg, MESSAGE, "obj", "Ljava/lang/Object;")?;
    if obj != 0 {
        if !crate::strings::is_string(e, obj) {
            return Err(Error::JavaLinkingUnavailable("Message.obj.toString".into()));
        }
        units.extend(" obj=".encode_utf16());
        units.extend_from_slice(&crate::strings::contents(e, obj)?);
    }
    let handler = reference(e, msg, MESSAGE, "target", "Landroid/os/Handler;")?;
    units.extend(
        format!(
            " target={} }} This message is already in use.",
            class(handler)?
        )
        .encode_utf16(),
    );
    let message = e.new_utf16_string(&units)?;
    Ok(Error::UncaughtJavaException {
        object: throwable::from_reference(e, throwable::ILLEGAL_STATE, message)?,
    })
}
