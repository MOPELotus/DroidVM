//! ContextImpl.java:1851–1873,1903–1948,3383–3385,3713–3715.
//! The two short overloads select the main handler and need no permission.
use super::{activity, Construction, Engine, Error, Register, Returned};
use crate::java::native_methods::{
    REGISTER_FLAGS, REGISTER_PERMISSION, REGISTER_PERMISSION_FLAGS, REGISTER_RECEIVER,
};

fn argument(reg: &Register) -> Result<u64, Error> {
    match reg {
        Register::Word(0) => Ok(0),
        Register::Reference(id) => Ok(*id),
        _ => Err(Error::InvalidJavaMethod(
            "expected a receiver registration reference".into(),
        )),
    }
}

pub(super) fn matches(desc: &str) -> bool {
    matches!(
        desc,
        REGISTER_RECEIVER | REGISTER_FLAGS | REGISTER_PERMISSION | REGISTER_PERMISSION_FLAGS
    )
}

pub(super) struct Registration {
    pub receiver: u64,
    pub filter: u64,
    pub permission: u64,
    pub flags: u32,
}

pub(super) fn register(
    e: &mut Engine,
    ctx: u64,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let (receiver, filter, permission, scheduler, flags) = match (desc, args) {
        (REGISTER_RECEIVER, [receiver, filter]) => (receiver, filter, 0, 0, 0),
        (REGISTER_FLAGS, [receiver, filter, Register::Word(flags)]) => {
            (receiver, filter, 0, 0, *flags)
        }
        (REGISTER_PERMISSION, [receiver, filter, permission, handler]) => (
            receiver,
            filter,
            argument(permission)?,
            argument(handler)?,
            0,
        ),
        (
            REGISTER_PERMISSION_FLAGS,
            [receiver, filter, permission, handler, Register::Word(flags)],
        ) => (
            receiver,
            filter,
            argument(permission)?,
            argument(handler)?,
            *flags,
        ),
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid registerReceiver arguments".into(),
            ))
        }
    };
    if permission != 0 && !crate::strings::is_string(e, permission) {
        return Err(Error::InvalidJavaObject(
            "expected a broadcast permission String".into(),
        ));
    }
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
    let dispatcher = e.primary_receiver_dispatcher(ctx, receiver, scheduler)?;
    activity::register(
        e,
        ctx,
        dispatcher,
        user,
        &Registration {
            receiver,
            filter,
            permission,
            flags,
        },
    )
}
