//! ContextImpl.java:1851–1853,1862–1866,1903–1938,3383–3385,3713–3715.
//! Two arguments imply no permission, no scheduler and flags = 0.
use super::{read_ref, Construction, Engine, Error, Register, Returned, IMPL};
use crate::java::values::Value;

fn argument(reg: &Register) -> Result<u64, Error> {
    match reg {
        Register::Word(0) => Ok(0),
        Register::Reference(id) => Ok(*id),
        _ => Err(Error::InvalidJavaMethod(
            "expected a receiver registration reference".into(),
        )),
    }
}

pub(super) fn register(e: &mut Engine, ctx: u64, args: &[Register]) -> Result<Returned, Error> {
    let [receiver, filter] = args else {
        return Err(Error::InvalidJavaMethod(
            "expected two registerReceiver arguments".into(),
        ));
    };
    let receiver = argument(receiver)?;
    let filter = argument(filter)?;
    if filter != 0
        && !e.java_instances.values.get(&filter).is_some_and(|o| {
            o.class == "android/content/IntentFilter" && o.construction == Construction::Complete
        })
    {
        return Err(Error::InvalidJavaObject(
            "expected a constructed IntentFilter".into(),
        ));
    }
    let user = read_ref(e, ctx, IMPL, "mUser", "Landroid/os/UserHandle;")?;
    let handle = e
        .java_instances
        .values
        .get(&user)
        .filter(|o| o.class == "android/os/UserHandle" && o.construction == Construction::Complete)
        .and_then(|o| {
            o.fields
                .get(&("android/os/UserHandle".into(), "mHandle".into(), "I".into()))
        });
    let Some(Value::Int(_user_id)) = handle else {
        return Err(Error::InvalidJavaObject(
            "missing ContextImpl user identifier".into(),
        ));
    };
    if receiver == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "BroadcastStickyCache.useCache for a null receiver".into(),
        ));
    }
    e.primary_receiver_dispatcher(ctx, receiver, 0)?;
    // ContextImpl.java:1934–1938 looks up AMS after publishing the dispatcher.
    let _service = e.activity_manager_service()?;
    Err(Error::JavaLinkingUnavailable(
        "IActivityManager.registerReceiverWithFeature".into(),
    ))
}
