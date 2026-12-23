//! Android 16 Handler.java:95–112,994–996. The looper owns the queue,
//! recycling and calling identity. Dispatch runs on its current guest tid.
use super::{native_virtual::handler_frame, thread_run, Frame, Register, Returned};
use crate::java::{
    bootstrap::handler::{CALLBACK, HANDLE},
    constructors::throwable,
    instances::Construction,
    linking::Dispatch,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const OWNER: &str = "android/os/Handler";
const MESSAGE: &str = "android/os/Message";
const RUNNABLE: &str = "Ljava/lang/Runnable;";

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == OWNER).then(|| Method {
        name: "dispatchMessage".into(),
        descriptor: HANDLE.into(),
        access_flags: 1,
        code: None,
    })
}

fn target(name: &str) -> MemberReference {
    MemberReference {
        owner: "Landroid/os/Handler;".into(),
        name: name.into(),
        descriptor: HANDLE.into(),
    }
}

pub(crate) fn dispatch_message(e: &mut Engine, handler: u64, message: u64) -> Result<(), Error> {
    let args = [Register::Reference(handler), Register::Reference(message)];
    let Some(entry) = handler_frame(
        e,
        "android/os/Looper",
        &target("dispatchMessage"),
        &args,
        Dispatch::Virtual,
    )?
    else {
        return Ok(());
    };
    match super::execute_entry(entry, Some(e))? {
        Returned::Void => Ok(()),
        _ => Err(Error::InvalidJavaMethod(
            "Handler.dispatchMessage returned a value".into(),
        )),
    }
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| Error::InvalidJavaObject(format!("invalid {owner} instance")))?;
    match instance.fields.get(&(owner.into(), name.into(), ty.into())) {
        Some(&Value::Reference(id)) => Ok(id),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}"))),
    }
}

pub(super) fn body(
    e: &mut Engine,
    handler: u64,
    message: u64,
) -> Result<Option<Frame<'static>>, Error> {
    if message == 0 {
        return Err(Error::UncaughtJavaException{object:throwable::null_with_message(e,"Attempt to read from field 'java.lang.Runnable android.os.Message.callback' on a null object reference")?});
    }
    let callback = reference(e, message, MESSAGE, "callback", RUNNABLE)?;
    if callback != 0 {
        let run = MemberReference {
            owner: RUNNABLE.into(),
            name: "run".into(),
            descriptor: "()V".into(),
        };
        return thread_run::frame(e, OWNER, &run, callback, Dispatch::Interface);
    }
    let callback = reference(e, handler, OWNER, "mCallback", CALLBACK)?;
    if callback != 0 {
        let method = MemberReference {
            owner: CALLBACK.into(),
            name: "handleMessage".into(),
            descriptor: "(Landroid/os/Message;)Z".into(),
        };
        let args = [Register::Reference(callback), Register::Reference(message)];
        let entry = super::native_virtual::managed(e, OWNER, &method, &args, Dispatch::Interface)?;
        match super::execute_entry(entry, Some(e))? {
            Returned::Word(1) => return Ok(None),
            Returned::Word(0) => {}
            _ => {
                return Err(Error::InvalidJavaMethod(
                    "Handler.Callback.handleMessage must return boolean".into(),
                ))
            }
        }
    }
    let args = [Register::Reference(handler), Register::Reference(message)];
    handler_frame(e, OWNER, &target("handleMessage"), &args, Dispatch::Virtual)
}
