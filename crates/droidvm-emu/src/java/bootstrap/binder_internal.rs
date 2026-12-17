//! Android 16 BinderInternal.java:41–65,174–180,289–291.
//! `android_util_Binder.cpp`:952–965,1346–1350 and ProcessState.cpp:177–190,
//! 331–340 preserve the identity of an explicitly supplied local context object.
use super::{class_value::store, new_default};
use crate::java::{
    arrays, assignability, classes,
    constructors::{self, class_value::construct},
    fields::Operand,
    instances,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "com/android/internal/os/BinderInternal";
const WATCHER: &str = "com/android/internal/os/BinderInternal$GcWatcher";
const DELEGATE: &str =
    "com/android/internal/os/BinderInternal$BinderProxyCountEventListenerDelegate";
const WEAK: &str = "Ljava/lang/ref/WeakReference;";
const LIST: &str = "Ljava/util/ArrayList;";
const RUNNABLES: &str = "[Ljava/lang/Runnable;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let weak = instances::allocate(e, OWNER, WEAK)?;
    let watcher = construct(e, &[WATCHER], |_, _, _| Ok(()))?;
    let constructor = MemberReference {
        owner: WEAK.into(),
        name: "<init>".into(),
        descriptor: "(Ljava/lang/Object;)V".into(),
    };
    if !constructors::invoke_argument(e, &constructor, weak, Some(Value::Reference(watcher)))? {
        return Err(Error::JavaLinkingUnavailable(
            "missing WeakReference(Object)".into(),
        ));
    }
    store(e, OWNER, "sGcWatcher", WEAK, Operand::Reference(weak))?;
    let list = new_default(e, OWNER, LIST)?;
    store(e, OWNER, "sGcWatchers", LIST, Operand::Reference(list))?;
    let tmp = arrays::allocate(e, OWNER, RUNNABLES, 1)?;
    store(e, OWNER, "sTmpWatchers", RUNNABLES, Operand::Reference(tmp))?;
    let delegate = construct(e, &[DELEGATE], |_, _, _| Ok(()))?;
    store(
        e,
        OWNER,
        "sBinderProxyCountEventListenerDelegate",
        &format!("L{DELEGATE};"),
        Operand::Reference(delegate),
    )
}

impl Engine {
    /// Bind an existing local Binder to guest process handle zero. No host
    /// driver is opened. Service cache entries are separate startup inputs.
    pub fn configure_binder_context_object(&mut self, object: u64) -> Result<(), Error> {
        self.check_local_binder(object)?;
        if !assignability::reference(self, object, "Landroid/os/IBinder;")? {
            return Err(Error::InvalidJavaObject(
                "context object does not implement IBinder".into(),
            ));
        }
        let slot = &mut self.java_methods.binder_holders.context_object;
        if slot.is_some() {
            return Err(Error::DeviceProfile(
                "Binder context object already bound".into(),
            ));
        }
        *slot = Some(object);
        Ok(())
    }

    /// Resolve the process-local guest object for `BinderInternal.getContextObject`.
    pub fn binder_context_object(&mut self) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let object = self
            .java_methods
            .binder_holders
            .context_object
            .ok_or_else(|| {
                Error::JavaLinkingUnavailable(
                    "BinderInternal.getContextObject() requires an explicit guest context object"
                        .into(),
                )
            })?;
        self.check_local_binder(object)?;
        Ok(object)
    }
}

#[cfg(test)]
mod tests;
