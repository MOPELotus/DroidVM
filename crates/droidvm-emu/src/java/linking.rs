//! Class method linking. Unsupported resolution paths fail explicitly.
mod virtual_method;
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(super) use virtual_method::{interface_method, resolve as virtual_method, Dispatch};
pub(super) fn static_method(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
) -> Result<String, Error> {
    super::validate_lookup(&target.name, &target.descriptor, true)?;
    let owner = super::classes::name(&target.owner)?;
    super::archive::ensure_loaded(engine, &owner)?;
    let definition = &engine.java_methods.classes[&owner].definition;
    let interface = definition.access_flags & 0x200 != 0;
    if interface
        && (definition.access_flags & 0x400 == 0
            || definition.parent.as_deref() != Some("Ljava/lang/Object;"))
    {
        return Err(Error::InvalidJavaMethod(
            "invalid interface declaration".into(),
        ));
    }
    if definition.access_flags & 1 == 0 && !super::classes::same_package(caller, &owner) {
        return Err(Error::InvalidJavaMethod(
            "inaccessible static target class".into(),
        ));
    }
    let (declaring, flags) = static_declaration(engine, owner, target)?;
    if interface && !matches!(flags & (7 | 0x400), 1 | 2) {
        return Err(Error::InvalidJavaMethod(
            "invalid static interface method".into(),
        ));
    }
    if flags & 8 == 0 {
        return Err(Error::InvalidJavaMethod(
            "invoke-static target is an instance method".into(),
        ));
    }
    if flags & 1 == 0 {
        if flags & 2 != 0 {
            if caller != declaring {
                return Err(Error::InvalidJavaMethod(
                    "private static method access".into(),
                ));
            }
        } else if !super::classes::same_package(caller, &declaring) {
            if flags & 4 == 0 {
                return Err(Error::InvalidJavaMethod(
                    "package static method access".into(),
                ));
            }
            if !super::assignability::subtype(engine, caller, &declaring)? {
                return Err(Error::InvalidJavaMethod(
                    "protected static method access".into(),
                ));
            }
        }
    }
    Ok(declaring)
}

// ART FindClassMethodWithSignature selects a declaration before checking
// the invocation kind. A nearer instance method must not be skipped.
fn static_declaration(
    engine: &mut Engine,
    mut name: String,
    target: &MemberReference,
) -> Result<(String, u32), Error> {
    use super::classes;
    let mut visited = std::collections::HashSet::new();
    let mut same_package = true;
    loop {
        if visited.len() >= 128 || !visited.insert(name.clone()) {
            return Err(Error::InvalidJavaMethod(
                "cyclic or excessive static method hierarchy".into(),
            ));
        }
        let class = &engine.java_methods.classes[&name].definition;
        if class.name != format!("L{name};") {
            return Err(Error::InvalidJavaMethod(
                "static class identity mismatch".into(),
            ));
        }
        let mut matches = class
            .methods
            .iter()
            .filter(|m| m.name == target.name && m.descriptor == target.descriptor);
        if let Some(method) = matches.next() {
            let flags = method.access_flags;
            if matches.next().is_some()
                || (visited.len() > 1 && (flags & 2 != 0 || (flags & 5 == 0 && !same_package)))
            {
                return Err(Error::InvalidJavaMethod(
                    "ambiguous or non-inherited static target".into(),
                ));
            }
            return Ok((name, flags));
        }
        // A static interface method is never inherited by a subinterface.
        if class.access_flags & 0x200 != 0 {
            return Err(Error::JavaLinkingUnavailable(
                "missing declared interface static method".into(),
            ));
        }
        // Bootstrap tables model selected declarations only. Missing entries
        // cannot prove that an ancestor's declaration is visible.
        let parent = class
            .parent
            .as_deref()
            .filter(|_| !super::bootstrap::owns(&name))
            .ok_or_else(|| {
                Error::JavaLinkingUnavailable(format!(
                    "static declaration unavailable for {}->{}{}",
                    target.owner, target.name, target.descriptor
                ))
            })?;
        let parent = classes::name(parent)?;
        super::archive::ensure_loaded(engine, &parent)?;
        classes::check_superclass(
            &name,
            &parent,
            engine.java_methods.classes[&parent].definition.access_flags,
        )?;
        same_package &= classes::same_package(&name, &parent);
        name = parent;
    }
}

/// Non-constructor invoke-direct resolves an exact private declaration, never virtual dispatch.
pub(super) fn direct_method(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
) -> Result<String, Error> {
    super::validate_lookup(&target.name, &target.descriptor, false)?;
    let owner = super::classes::name(&target.owner)?;
    super::archive::ensure_loaded(engine, &owner)?;
    let definition = &engine.java_methods.classes[&owner].definition;
    let method = definition
        .methods
        .iter()
        .find(|method| method.name == target.name && method.descriptor == target.descriptor)
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable("direct method declaration unavailable".into())
        })?;
    if target.name == "<init>"
        || method.access_flags & (8 | 0x10000) != 0
        || method.access_flags & 2 == 0
        || caller != owner
    {
        return Err(Error::InvalidJavaMethod(
            "invoke-direct requires a private instance method of the caller class".into(),
        ));
    }
    let instance = engine.java_instances.values.get(&receiver).ok_or_else(|| {
        Error::InvalidJavaObject(
            "null or unknown direct receiver; Java exception delivery unavailable".into(),
        )
    })?;
    match instance.construction {
        super::instances::Construction::Complete => {}
        super::instances::Construction::Running(tid) if tid == engine.current_tid => {}
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "direct receiver construction/verification unavailable".into(),
            ))
        }
    }
    let actual = instance.class.clone();
    if !super::assignability::subtype(engine, &actual, &owner)? {
        return Err(Error::InvalidJavaObject(
            "direct receiver is outside declaring class hierarchy".into(),
        ));
    }
    Ok(owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn engine(class_flags: u32, method_flags: u32) -> Engine {
        let mut engine = Engine::new().unwrap();
        let definition = droidvm_apk::dex::Class {
            name: "Lpkg/Owner;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: class_flags,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![droidvm_apk::dex::Method {
                name: "call".into(),
                descriptor: "()V".into(),
                access_flags: method_flags,
                code: None,
            }],
        };
        engine.java_methods.classes.insert(
            "pkg/Owner".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
        engine
    }
    fn target() -> MemberReference {
        MemberReference {
            owner: "Lpkg/Owner;".into(),
            name: "call".into(),
            descriptor: "()V".into(),
        }
    }
    #[test]
    fn public_static_links_without_implicitly_initializing_or_creating_ids() {
        let mut engine = engine(1, 9);
        assert_eq!(
            static_method(&mut engine, "other/Caller", &target()).unwrap(),
            "pkg/Owner"
        );
        assert_eq!(
            engine.java_methods.classes["pkg/Owner"].state,
            super::super::classes::State::Uninitialized
        );
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn access_rules_and_instance_static_mismatch_fail_explicitly() {
        assert!(static_method(&mut engine(0, 9), "other/Caller", &target()).is_err());
        assert!(static_method(&mut engine(1, 1), "pkg/Owner", &target()).is_err());
        assert!(static_method(&mut engine(1, 10), "pkg/Peer", &target()).is_err());
        assert!(static_method(&mut engine(1, 10), "pkg/Owner", &target()).is_ok());
        assert!(static_method(&mut engine(1, 8), "pkg/Peer", &target()).is_ok());
        assert!(static_method(&mut engine(1, 8), "other/Caller", &target()).is_err());
        let mut e = engine(1, 12);
        assert!(matches!(
            static_method(&mut e, "other/Caller", &target()),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
    }
    #[test]
    fn inherited_static_access_tracks_each_package_and_the_actual_caller() {
        use super::super::classes::{RuntimeClass, State};
        for (flags, middle, caller, allowed) in [
            (9, "other/Middle", "third/Caller", true),
            (12, "other/Middle", "pkg/Leaf", true),
            (12, "other/Middle", "other/Middle", true),
            (12, "other/Middle", "java/lang/Object", false),
            (8, "other/Middle", "pkg/Leaf", false),
            (8, "pkg/Middle", "pkg/Leaf", true),
            (10, "pkg/Middle", "pkg/Owner", false),
        ] {
            let mut e = engine(1, flags);
            for (name, parent) in [(middle, "pkg/Owner"), ("pkg/Leaf", middle)] {
                let class = droidvm_apk::dex::Class {
                    name: format!("L{name};"),
                    parent: Some(format!("L{parent};")),
                    interfaces: vec![],
                    access_flags: 1,
                    static_values_offset: 0,
                    fields: vec![],
                    methods: vec![],
                };
                e.java_methods
                    .classes
                    .insert(name.into(), RuntimeClass::new(class).unwrap());
            }
            let mut reference = target();
            reference.owner = "Lpkg/Leaf;".into();
            let result = static_method(&mut e, caller, &reference);
            if allowed {
                assert_eq!(result.unwrap(), "pkg/Owner");
            } else {
                assert!(matches!(result, Err(Error::InvalidJavaMethod(_))));
            }
            for name in [middle, "pkg/Owner", "pkg/Leaf"] {
                assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
            }
        }
    }

    #[test]
    fn interface_static_method_access_requires_a_valid_declaration() {
        assert!(static_method(&mut engine(0x601, 9), "pkg/Peer", &target()).is_ok());
        assert!(static_method(&mut engine(0x601, 10), "pkg/Owner", &target()).is_ok());
        for (class_flags, method_flags) in [(0x201, 9), (0x601, 10), (0x601, 12), (0x601, 0x409)] {
            assert!(matches!(
                static_method(
                    &mut engine(class_flags, method_flags),
                    "pkg/Peer",
                    &target()
                ),
                Err(Error::InvalidJavaMethod(_))
            ));
        }
        let mut reference = target();
        reference.name = "missing".into();
        assert!(matches!(
            static_method(&mut engine(1, 9), "pkg/Peer", &reference),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}
