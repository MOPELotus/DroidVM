//! Android 16 Handler.java:705–710,731–740,754–763. Timed wrappers call
//! the overridable sendMessageAtTime; front-of-queue methods bypass it.
use super::{check_null_virtual, resolved_frame, Dispatch, Engine, Error, Frame, Register};
use crate::java::{bootstrap::handler::send, bytecode::Returned, linking::virtual_method};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/os/Handler";

pub(super) fn matches(target: &MemberReference) -> bool {
    send::METHODS.contains(&(target.name.as_str(), target.descriptor.as_str()))
}

fn verify(e: &Engine, index: usize) -> Result<(), Error> {
    let class = &e.java_methods.classes[OWNER];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.code.is_some()
        || !send::definitions(OWNER).any(|v| {
            v.name == method.name
                && v.descriptor == method.descriptor
                && v.access_flags == method.access_flags
        })
    {
        return Err(Error::InvalidJavaMethod(
            "invalid Handler declaration".into(),
        ));
    }
    Ok(())
}

pub(super) fn invoke(
    frame: &mut Frame<'_>,
    e: &mut Engine,
    target: &MemberReference,
    handler: u64,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if handler == 0 {
        check_null_virtual(e, target)?;
    }
    let (owner, index) = virtual_method(e, &frame.class, target, handler, dispatch)?;
    if owner != OWNER {
        return resolved_frame(e, owner, index, args).map(Some);
    }
    verify(e, index)?;
    if target.name.starts_with("has") || target.name.starts_with("remove") {
        frame.pending_result = Some(send::filter_messages(e, handler, &target.name, &args[1..])?);
        return Ok(None);
    }
    let (msg, when) = send::prepare(e, &target.name, &args[1..])?;
    if target.name != "sendMessageAtTime" && !target.name.ends_with("AtFrontOfQueue") {
        let at = MemberReference {
            owner: "Landroid/os/Handler;".into(),
            name: "sendMessageAtTime".into(),
            descriptor: send::AT.into(),
        };
        let (owner, index) = virtual_method(e, OWNER, &at, handler, Dispatch::Virtual)?;
        if owner != OWNER {
            let args = [
                Register::Reference(handler),
                Register::Reference(msg),
                Register::Word(when as u32),
                Register::Word((when >> 32) as u32),
            ];
            return resolved_frame(e, owner, index, &args).map(Some);
        }
        verify(e, index)?;
    }
    send::deliver(e, handler, msg, when)?;
    frame.pending_result = Some(Returned::Word(1));
    Ok(None)
}
