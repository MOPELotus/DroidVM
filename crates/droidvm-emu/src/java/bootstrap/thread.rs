//! Android 16 Thread.<clinit>. The subclass audit cache lives in a lazy nested class.
use crate::java::{
    classes::{self, State},
    constructors, fields, instances,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/lang/Thread";

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    let class = &e.java_methods.classes[OWNER];
    if name != OWNER
        || class.source.is_some()
        || class.state != State::Initializing(e.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    super::shapes::set_array(
        e,
        OWNER,
        "EMPTY_STACK_TRACE",
        "[Ljava/lang/StackTraceElement;",
        0,
    )?;
    classes::initialize_engine(e, "java/lang/RuntimePermission", e.current_tid)?;
    let ty = "Ljava/lang/RuntimePermission;";
    let object = instances::allocate(e, OWNER, ty)?;
    let name = e.intern_utf16_string(
        &"enableContextClassLoaderOverride"
            .encode_utf16()
            .collect::<Vec<_>>(),
    )?;
    constructors::runtime_permission(e, object, name)?;
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &MemberReference {
            owner: format!("L{OWNER};"),
            name: "SUBCLASS_IMPLEMENTATION_PERMISSION".into(),
            descriptor: ty.into(),
        },
        2,
        fields::Operand::Reference(object),
    )
}
