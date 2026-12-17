//! ContextParams.java:52–70,115–134,236–241 (Android 16).
use super::class_value::store;
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const PARAMS: &str = "android/content/ContextParams";
const TYPE: &str = "Landroid/content/ContextParams;";
const BUILDER: &str = "android/content/ContextParams$Builder";
const SET: &str = "Ljava/util/Set;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let builder = construct(e, &[BUILDER], |e, id, owner| {
        let target = MemberReference {
            owner: "Ljava/util/Collections;".into(),
            name: "EMPTY_SET".into(),
            descriptor: SET.into(),
        };
        let Operand::Reference(set) = fields::read(e, owner, &target, 2)? else {
            return Err(Error::InvalidJavaField("EMPTY_SET".into()));
        };
        if set == 0 {
            return Err(Error::InvalidJavaObject("null empty set".into()));
        }
        assign(
            e,
            id,
            owner,
            "mRenouncedPermissions",
            SET,
            Value::Reference(set),
        )
    })?;
    let params = construct(e, &[PARAMS], |e, id, owner| {
        for (name, ty) in [
            ("mAttributionTag", "Ljava/lang/String;"),
            ("mNext", "Landroid/content/AttributionSource;"),
            ("mRenouncedPermissions", SET),
            ("mShouldRegisterAttributionSource", "Z"),
        ] {
            let value = e.java_instances.values[&builder].fields
                [&(BUILDER.into(), name.into(), ty.into())]
                .clone();
            assign(e, id, owner, name, ty, value)?;
        }
        Ok(())
    })?;
    store(e, PARAMS, "EMPTY", TYPE, Operand::Reference(params))
}

impl Engine {
    /// Obtain the default Android context parameters without registering
    /// an attribution source or querying a permission service.
    pub fn empty_context_params(&mut self) -> Result<u64, Error> {
        crate::java::classes::initialize_engine(self, PARAMS, self.current_tid)?;
        match self.java_methods.classes[PARAMS]
            .fields
            .get(&("EMPTY".into(), TYPE.into()))
        {
            Some(Value::Reference(id)) if *id != 0 => Ok(*id),
            _ => Err(Error::InvalidJavaField("ContextParams.EMPTY".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_params_share_the_vm_empty_set_and_do_not_request_registration() {
        let mut e = Engine::new().unwrap();
        let id = e.empty_context_params().unwrap();
        assert_eq!(id, e.empty_context_params().unwrap());
        let obj = &e.java_instances.values[&id];
        let field =
            |name: &str, ty: &str| obj.fields[&(PARAMS.into(), name.into(), ty.into())].clone();
        assert_eq!(
            field("mRenouncedPermissions", SET),
            e.java_methods.classes["java/util/Collections"].fields
                [&("EMPTY_SET".into(), SET.into())]
        );
        assert_eq!(
            field("mAttributionTag", "Ljava/lang/String;"),
            Value::Reference(0)
        );
        assert_eq!(
            field("mNext", "Landroid/content/AttributionSource;"),
            Value::Reference(0)
        );
        assert_eq!(
            field("mShouldRegisterAttributionSource", "Z"),
            Value::Boolean(false)
        );
    }
}
