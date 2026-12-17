//! IActivityManager.aidl:17,91 and Android 16 system/tools/aidl
//! `generate_java_binder.cpp:326–370,1087–1113`.
use crate::java::{
    assignability,
    bootstrap::binder,
    bytecode::{Register, Returned},
    classes,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) const TYPE: &str = "Landroid/app/IActivityManager;";
const STUB: &str = "android/app/IActivityManager$Stub";

pub(super) fn as_interface(e: &mut Engine, object: u64) -> Result<u64, Error> {
    classes::initialize_engine(e, STUB, e.current_tid)?;
    if object == 0 {
        return Ok(0);
    }
    let field = MemberReference {
        owner: format!("L{STUB};"),
        name: "DESCRIPTOR".into(),
        descriptor: "Ljava/lang/String;".into(),
    };
    let Operand::Reference(descriptor) = fields::read(e, STUB, &field, 2)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    let query = MemberReference {
        owner: "Landroid/os/IBinder;".into(),
        name: "queryLocalInterface".into(),
        descriptor: "(Ljava/lang/String;)Landroid/os/IInterface;".into(),
    };
    let Some(Returned::Reference(owner)) = binder::invoke(
        e,
        STUB,
        &query,
        object,
        &[Register::Reference(descriptor)],
        0x72,
    )?
    else {
        return Err(Error::JavaLinkingUnavailable("IActivityManager.Stub.asInterface requires the guest IBinder.queryLocalInterface override".into()));
    };
    if owner != 0 && assignability::reference(e, owner, TYPE)? {
        return Ok(owner);
    }
    Err(Error::JavaLinkingUnavailable("IActivityManager.Stub.asInterface requires IActivityManager.Stub.Proxy for a non-local interface".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn null_is_returned_without_an_interface_query() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert_eq!(as_interface(&mut e, 0).unwrap(), 0);
        assert_eq!(
            e.java_methods.classes[STUB].state,
            classes::State::Initialized
        );
    }
}
