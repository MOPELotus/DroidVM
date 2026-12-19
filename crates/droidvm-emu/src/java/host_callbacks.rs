//! Explicit host callbacks for application classes the guest calls through JNI.
//!
//! A reference implementation answered device queries and similar
//! application-class calls from the host side instead of executing their DEX
//! bodies. Those bodies reach `Context`, `PackageManager`, JSON binding and
//! monitor helpers, so running them requires a large framework surface.
//!
//! Every callback is registered explicitly by the caller. Nothing is defaulted:
//! an unregistered signature keeps failing inside the DEX body, so a missing
//! binding is never silently replaced by a fabricated answer.
use super::{Descriptor, Type};
use crate::{Engine, Error};

/// One host answer for a `(class, name, descriptor)` triple.
#[derive(Clone, Debug, PartialEq)]
pub enum HostCallbackResult {
    Void,
    Boolean(bool),
    Int(i32),
    Long(i64),
    /// A VM object identity created by the caller, or null. Registration
    /// checks the identity. JNI checks assignability to the declared result
    /// before publishing the reference, once the application is available.
    Reference(u64),
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

/// Declared result type of a registered callback.
fn result_kind(descriptor: &str) -> Result<&'static str, Error> {
    let parsed = Descriptor::parse(descriptor)?;
    Ok(match parsed.result.as_ref() {
        None => "V",
        Some(Type::Primitive(b'Z')) => "Z",
        Some(Type::Primitive(b'I')) => "I",
        Some(Type::Primitive(b'J')) => "J",
        Some(Type::Object(_) | Type::Array(..)) => "L",
        Some(_) => return Err(invalid("host callback result type is not supported")),
    })
}

fn validate(
    e: &Engine,
    class: &str,
    name: &str,
    descriptor: &str,
    result: &HostCallbackResult,
) -> Result<(), Error> {
    let kind = result_kind(descriptor)?;
    let matches = matches!(
        (kind, result),
        ("V", HostCallbackResult::Void)
            | ("Z", HostCallbackResult::Boolean(_))
            | ("I", HostCallbackResult::Int(_))
            | ("J", HostCallbackResult::Long(_))
            | ("L", HostCallbackResult::Reference(_))
    );
    if !matches {
        return Err(invalid("host callback answer differs from declared result"));
    }
    if class.is_empty() || name.is_empty() || name.starts_with('<') {
        return Err(invalid("invalid host callback owner or name"));
    }
    // A callback may be registered before its APK is bound. Verify VM
    // identity now and resolve the return hierarchy at JNI invocation.
    if let HostCallbackResult::Reference(id) = result {
        if *id != 0 {
            super::assignability::reference_descriptor(e, *id)?;
        }
    }
    Ok(())
}

impl Engine {
    /// Register one host answer for an application static method.
    ///
    /// The declared result type must match the answer. Registering the same
    /// signature twice is an error, so a later binding never silently replaces
    /// an earlier one.
    pub fn register_static_callback(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        result: HostCallbackResult,
    ) -> Result<(), Error> {
        validate(self, class, name, descriptor, &result)?;
        let key = (class.to_owned(), name.to_owned(), descriptor.to_owned());
        if self.host_callbacks.contains_key(&key) {
            return Err(invalid("host callback already registered"));
        }
        self.host_callbacks
            .try_reserve(1)
            .map_err(|_| Error::Allocation("host callback registry allocation failed".into()))?;
        self.host_callbacks.insert(key, result);
        Ok(())
    }

    /// Look up a registered answer. `None` means the DEX body must run.
    pub(crate) fn static_callback(
        &self,
        class: &str,
        name: &str,
        descriptor: &str,
    ) -> Option<&HostCallbackResult> {
        self.host_callbacks
            .get(&(class.to_owned(), name.to_owned(), descriptor.to_owned()))
    }

    /// Register one host answer for an application instance method.
    ///
    /// This answers a call the guest makes on an allocated-but-unconstructed
    /// receiver, such as an abstract logging or callback object. The DEX body
    /// is not entered, so a receiver that was never constructed cannot reach
    /// uninitialized fields.
    pub fn register_instance_callback(
        &mut self,
        class: &str,
        name: &str,
        descriptor: &str,
        result: HostCallbackResult,
    ) -> Result<(), Error> {
        validate(self, class, name, descriptor, &result)?;
        let key = (class.to_owned(), name.to_owned(), descriptor.to_owned());
        if self.host_instance_callbacks.contains_key(&key) {
            return Err(invalid("host callback already registered"));
        }
        self.host_instance_callbacks
            .try_reserve(1)
            .map_err(|_| Error::Allocation("host callback registry allocation failed".into()))?;
        self.host_instance_callbacks.insert(key, result);
        Ok(())
    }

    /// Look up a registered instance answer. `None` means the DEX body must run.
    pub(crate) fn instance_callback(
        &self,
        class: &str,
        name: &str,
        descriptor: &str,
    ) -> Option<&HostCallbackResult> {
        self.host_instance_callbacks.get(&(
            class.to_owned(),
            name.to_owned(),
            descriptor.to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrations_are_explicit_typed_and_not_replaceable() {
        let mut e = Engine::new().unwrap();
        e.register_static_callback(
            "example/app/Bridge",
            "getAppVersionName",
            "(Ljava/lang/String;)Ljava/lang/String;",
            HostCallbackResult::Reference(0),
        )
        .unwrap();
        assert_eq!(
            e.static_callback(
                "example/app/Bridge",
                "getAppVersionName",
                "(Ljava/lang/String;)Ljava/lang/String;",
            ),
            Some(&HostCallbackResult::Reference(0))
        );
        let answer = e.new_string("version").unwrap();
        // A second registration for the same signature is rejected.
        assert!(e
            .register_static_callback(
                "example/app/Bridge",
                "getAppVersionName",
                "(Ljava/lang/String;)Ljava/lang/String;",
                HostCallbackResult::Reference(answer),
            )
            .is_err());
        // A different descriptor is a different binding.
        e.register_static_callback(
            "example/app/Bridge",
            "getAppVersionName",
            "()Ljava/lang/String;",
            HostCallbackResult::Reference(answer),
        )
        .unwrap();
        // An unregistered signature has no answer, so the DEX body runs.
        assert_eq!(
            e.static_callback("example/app/Bridge", "getDensity", "()Ljava/lang/String;"),
            None
        );
    }

    #[test]
    fn invalid_callback_reference_does_not_reserve_the_signature() {
        let mut e = Engine::new().unwrap();
        for register in [
            Engine::register_static_callback,
            Engine::register_instance_callback,
        ] {
            assert!(register(
                &mut e,
                "test/Bridge",
                "values",
                "()[I",
                HostCallbackResult::Reference(u64::MAX)
            )
            .is_err());
            register(
                &mut e,
                "test/Bridge",
                "values",
                "()[I",
                HostCallbackResult::Reference(0),
            )
            .unwrap();
        }
    }

    #[test]
    fn answers_must_match_the_declared_result_type() {
        let mut e = Engine::new().unwrap();
        for (descriptor, answer) in [
            ("()V", HostCallbackResult::Boolean(true)),
            ("()Z", HostCallbackResult::Void),
            ("()I", HostCallbackResult::Long(1)),
            ("()J", HostCallbackResult::Int(1)),
            ("()Ljava/lang/String;", HostCallbackResult::Int(1)),
            ("()F", HostCallbackResult::Int(1)),
        ] {
            assert!(
                e.register_instance_callback("test/Owner", "m", descriptor, answer.clone())
                    .is_err(),
                "accepted instance {descriptor}"
            );
            assert!(
                e.register_static_callback("test/Owner", "m", descriptor, answer)
                    .is_err(),
                "accepted {descriptor}"
            );
        }
        for (descriptor, answer) in [
            ("()V", HostCallbackResult::Void),
            ("()Z", HostCallbackResult::Boolean(true)),
            ("()I", HostCallbackResult::Int(1)),
            ("()J", HostCallbackResult::Long(1)),
            ("()Ljava/lang/String;", HostCallbackResult::Reference(0)),
        ] {
            e.register_instance_callback("test/Owner", "m", descriptor, answer.clone())
                .unwrap();
            e.register_static_callback("test/Owner", "m", descriptor, answer)
                .unwrap();
        }
    }

    #[test]
    fn constructors_and_empty_owners_are_rejected() {
        let mut e = Engine::new().unwrap();
        for (class, name) in [("test/Owner", "<init>"), ("", "m"), ("test/Owner", "")] {
            assert!(e
                .register_instance_callback(class, name, "()V", HostCallbackResult::Void)
                .is_err());
        }
        assert!(e
            .register_static_callback("test/Owner", "<init>", "()V", HostCallbackResult::Void)
            .is_err());
        assert!(e
            .register_static_callback("", "m", "()V", HostCallbackResult::Void)
            .is_err());
        assert!(e
            .register_static_callback("test/Owner", "", "()V", HostCallbackResult::Void)
            .is_err());
    }
}
