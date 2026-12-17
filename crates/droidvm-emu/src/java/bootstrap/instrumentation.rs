//! Android 16 Instrumentation.java:87–149,2390–2396.
use super::{class_value::store, log, new_default};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};

const OWNER: &str = "android/app/Instrumentation";
pub(super) const TYPE: &str = "Landroid/app/Instrumentation;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, log::OWNER, e.current_tid)?;
    let verbose = e.main_log.is_loggable(2);
    store(e, OWNER, "VERBOSE", "Z", Operand::Word(u32::from(verbose)))?;
    classes::initialize_engine(e, "android/os/Build", e.current_tid)?;
    match e.build_debuggable {
        None => return Err(Error::DeviceProfile("missing Build.IS_DEBUGGABLE".into())),
        Some(true) => {
            return Err(Error::JavaLinkingUnavailable(
                "Instrumentation persist.wm.debug activity properties".into(),
            ))
        }
        Some(false) => {}
    }
    for name in ["DEBUG_START_ACTIVITY", "DEBUG_FINISH_ACTIVITY"] {
        store(e, OWNER, name, "Z", Operand::Word(0))?;
    }
    Ok(())
}

pub(super) fn create(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[OWNER], |e, id, owner| {
        let lock = new_default(e, owner, "Ljava/lang/Object;")?;
        assign(
            e,
            id,
            owner,
            "mSync",
            "Ljava/lang/Object;",
            Value::Reference(lock),
        )?;
        let metrics = e.new_empty_bundle()?;
        assign(
            e,
            id,
            owner,
            "mPerfMetrics",
            "Landroid/os/Bundle;",
            Value::Reference(metrics),
        )
    })
}

pub(super) fn basic_init(e: &mut Engine, id: u64, at: u64) -> Result<(), Error> {
    fields::write_instance(
        e,
        OWNER,
        "basicInit",
        &droidvm_apk::dex::MemberReference {
            owner: TYPE.into(),
            name: "mThread".into(),
            descriptor: "Landroid/app/ActivityThread;".into(),
        },
        2,
        id,
        Operand::Reference(at),
    )
}
