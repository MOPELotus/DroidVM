//! Android 16 Instrumentation.java:1380–1382 and Application.java:264–265.
use super::{Dispatch, Engine, Error, Frame, Register};
use crate::java::{instances::Construction, linking::virtual_method};
use crate::jni;
use droidvm_apk::dex::MemberReference;

const APP: &str = "Landroid/app/Application;";

pub(super) fn matches_target(target: &MemberReference) -> bool {
    target.owner == APP && target.name == "onCreate" && target.descriptor == "()V"
}

pub(super) fn frame(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if receiver == 0 {
        super::check_null_virtual(engine, target)?;
    }
    let (owner, index) = virtual_method(engine, caller, target, receiver, dispatch)?;
    if owner != "android/app/Application" {
        return super::resolved_frame(engine, owner, index, &[Register::Reference(receiver)])
            .map(Some);
    }
    let class = &engine.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Application.onCreate declaration".into(),
        ));
    }
    // Application.onCreate has an empty body. Only the resolved framework
    // implementation may return without executing a DEX frame.
    Ok(None)
}

impl Engine {
    /// Execute the default Instrumentation callback. The caller controls
    /// attachment and startup ordering, as with Application.attach.
    pub fn call_application_on_create(&mut self, app: u64) -> Result<(), Error> {
        if jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "onCreate with a pending exception".into(),
            ));
        }
        if !self
            .java_instances
            .values
            .get(&app)
            .is_some_and(|o| o.construction == Construction::Complete)
        {
            return Err(Error::InvalidJavaObject(
                "expected a constructed Application".into(),
            ));
        }
        let target = MemberReference {
            owner: APP.into(),
            name: "onCreate".into(),
            descriptor: "()V".into(),
        };
        let Some(entry) = frame(
            self,
            "android/app/Instrumentation",
            &target,
            app,
            Dispatch::Virtual,
        )?
        else {
            return Ok(());
        };
        match super::super::execute_entry(entry, Some(self)) {
            Ok(super::super::Returned::Void) => Ok(()),
            Ok(_) => Err(Error::InvalidJavaMethod(
                "non-void Application.onCreate".into(),
            )),
            Err(Error::UncaughtJavaException { object }) => {
                jni::raise(self, object)?;
                Err(self.report_java_exception(Error::UncaughtJavaException { object }))
            }
            Err(error) => Err(error),
        }
    }
}
