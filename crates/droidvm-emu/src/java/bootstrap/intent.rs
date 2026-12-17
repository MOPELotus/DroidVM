// Android 16 Intent.java:7872–7897,8017,10211,12522–12534,12727.
use super::{class_value::store, parcelling};
use crate::java::{
    constructors::{
        assign,
        class_value::{construct, construct_on},
    },
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const OWNER: &str = "android/content/Intent";
const CONSUMER: &str = "Ljava/util/function/Consumer;";
const STRING: &str = "Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let mirror = e.intern_class(OWNER)?;
    let target = MemberReference {
        owner: "Landroid/os/Bundle;".into(),
        name: "intentClass".into(),
        descriptor: "Ljava/lang/Class;".into(),
    };
    fields::write(e, OWNER, "<clinit>", &target, 2, Operand::Reference(mirror))?;
    for (key, owner) in [
        (
            "MARK_TRUSTED_TOKEN_PRESENT_ACTION",
            "android/content/Intent$$VmMark",
        ),
        (
            "ENABLE_TOKEN_VERIFY_ACTION",
            "android/content/Intent$$VmVerify",
        ),
    ] {
        let id = construct(e, &[owner], |_, _, _| Ok(()))?;
        store(e, OWNER, key, CONSUMER, Operand::Reference(id))?;
    }
    parcelling::creator(e, OWNER)
}

impl Engine {
    /// Construct a local, action-only intent. Zero is a null action.
    pub fn new_action_intent(&mut self, action: u64) -> Result<u64, Error> {
        self.construct_action_intent(None, action)
    }

    // Intent.java:7894,7917,8017–8019,10211–10213. Both constructors
    // leave the action null when no action string was supplied.
    pub(in crate::java) fn construct_action_intent(
        &mut self,
        receiver: Option<u64>,
        action: u64,
    ) -> Result<u64, Error> {
        if action != 0 && !crate::strings::is_string(self, action) {
            return Err(Error::InvalidJavaObject("invalid Intent action".into()));
        }
        construct_on(self, &[OWNER], receiver, |e, id, _| {
            assign(e, id, OWNER, "mContentUserHint", "I", Value::Int(-2))?;
            let canonical = if action == 0 {
                0
            } else {
                crate::strings::intern_object(e, action)?
            };
            assign(e, id, OWNER, "mAction", STRING, Value::Reference(canonical))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn action_only_intents_publish_the_bundle_class_and_intern_the_action() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let first = e.new_string("example.action").unwrap();
        let other = e.new_string("example.action").unwrap();
        assert_ne!(first, other);
        for (input, expected) in [(first, first), (other, first), (0, 0)] {
            let id = e.new_action_intent(input).unwrap();
            let fields = &e.java_instances.values[&id].fields;
            assert_eq!(
                fields[&(OWNER.into(), "mAction".into(), STRING.into())],
                Value::Reference(expected)
            );
            assert_eq!(
                fields[&(OWNER.into(), "mContentUserHint".into(), "I".into())],
                Value::Int(-2)
            );
            assert!(e.new_action_intent(id).is_err());
        }
        let mirror = e.intern_class(OWNER).unwrap();
        assert_eq!(
            e.java_methods.classes["android/os/Bundle"].fields
                [&("intentClass".into(), "Ljava/lang/Class;".into())],
            Value::Reference(mirror)
        );
        let statics = &e.java_methods.classes[OWNER].fields;
        let [one, two] = [
            "MARK_TRUSTED_TOKEN_PRESENT_ACTION",
            "ENABLE_TOKEN_VERIFY_ACTION",
        ]
        .map(|key| statics[&(key.into(), CONSUMER.into())].clone());
        assert_ne!(one, two);
        assert_ne!(one, Value::Reference(0));
        assert_ne!(two, Value::Reference(0));
    }
}
