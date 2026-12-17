//! ContextImpl.java:1851–1853,1862–1866,1903–1948,3383–3385,3713–3715.
//! Two arguments imply no permission, no scheduler and flags = 0.
use super::{activity, Construction, Engine, Error, Register, Returned};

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
    let user = activity::user_id(e, ctx)?;
    if receiver == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "BroadcastStickyCache.useCache for a null receiver".into(),
        ));
    }
    let dispatcher = e.primary_receiver_dispatcher(ctx, receiver, 0)?;
    activity::register(e, ctx, receiver, dispatcher, filter, user)
}
