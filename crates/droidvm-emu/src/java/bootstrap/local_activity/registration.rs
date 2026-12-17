//! BroadcastController.java:296–614. Only a registered dispatcher on the
//! current published process can enter this service.
use super::{field, invalid, local_binder, process, Engine, Error, Register, Value};
use crate::broadcast::registry::{Filter, Registration, Request};
use crate::strings;

fn validate_dispatcher(e: &Engine, id: u64, thread: u64) -> Result<(), Error> {
    const INNER: &str = "android/app/LoadedApk$ReceiverDispatcher$InnerReceiver";
    const RD: &str = "android/app/LoadedApk$ReceiverDispatcher";
    local_binder(e, id, "android.content.IIntentReceiver")?;
    if field(
        e,
        id,
        INNER,
        "mApplicationThread",
        "Landroid/app/IApplicationThread;",
    )? != thread
    {
        return Err(invalid());
    }
    let weak = field(e, id, INNER, "mDispatcher", "Ljava/lang/ref/WeakReference;")?;
    let rd = field(
        e,
        weak,
        "java/lang/ref/Reference",
        "referent",
        "Ljava/lang/Object;",
    )?;
    if field(
        e,
        rd,
        RD,
        "mIIntentReceiver",
        "Landroid/content/IIntentReceiver$Stub;",
    )? != id
    {
        return Err(invalid());
    }
    Ok(())
}

fn check_filter(e: &Engine, id: u64) -> Result<(), Error> {
    const FILTER: &str = "android/content/IntentFilter";
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.class == FILTER)
        .ok_or_else(invalid)?;
    for ((class, name, ty), value) in &obj.fields {
        if class == FILTER && name != "mActions" && *value != Value::zero(ty)? {
            return Err(Error::JavaLinkingUnavailable(format!(
                "local activity service requires an action-only filter: {name}"
            )));
        }
    }
    Ok(())
}

pub(super) fn register(e: &mut Engine, args: &[Register]) -> Result<u64, Error> {
    use Register::{Reference as R, Word as W};
    let &[R(_), R(thread), R(package), R(feature), R(receiver), R(dispatcher), R(filter), R(permission), W(user_id), W(flags)] =
        args
    else {
        return Err(invalid());
    };
    let caller = process(e)?;
    if thread != caller.thread || strings::contents(e, package)? != caller.package {
        return Err(invalid());
    }
    validate_dispatcher(e, dispatcher, thread)?;
    check_filter(e, filter)?;
    let optional = |v| (v != 0).then(|| strings::contents(e, v)).transpose();
    let filter = Filter {
        actions: e.intent_filter_actions(filter)?,
        receiver_id: strings::contents(e, receiver)?,
        feature: optional(feature)?,
        permission: optional(permission)?,
        flags,
    };
    let registry = &mut e
        .java_methods
        .local_activity
        .as_mut()
        .ok_or_else(invalid)?
        .registry;
    match registry.register(
        &caller,
        Request {
            dispatcher,
            user_id,
            filter,
        },
    ) {
        // Both user scopes were checked. No matching sticky intent exists.
        Ok(Registration::Added) => Ok(0),
        Ok(Registration::Duplicate) => Err(Error::JavaLinkingUnavailable(
            "duplicate receiver filter requires Slog.w".into(),
        )),
        Err(failure) => Err(Error::JavaLinkingUnavailable(format!(
            "local broadcast registration: {failure:?}"
        ))),
    }
}
