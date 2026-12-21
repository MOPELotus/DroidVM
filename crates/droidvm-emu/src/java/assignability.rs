//! Reference typing from VM identity and loaded hierarchy, without class initialization.
use crate::{Engine, Error};
use std::collections::HashSet;
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}
pub(super) fn reference_descriptor(engine: &Engine, object: u64) -> Result<String, Error> {
    if let Some(descriptor) = super::arrays::descriptor(engine, object) {
        return Ok(descriptor.into());
    }
    if let Some(instance) = engine.java_instances.values.get(&object) {
        return Ok(format!("L{};", instance.class));
    }
    if crate::strings::is_string(engine, object) {
        return Ok("Ljava/lang/String;".into());
    }
    if super::types::is_mirror(engine, object) {
        return Ok("Ljava/lang/Class;".into());
    }
    Err(invalid("unknown reference in field assignment"))
}
pub(super) fn reference(engine: &mut Engine, object: u64, target: &str) -> Result<bool, Error> {
    let descriptor = super::Descriptor::parse(&format!("(){target}"))?;
    if !matches!(
        descriptor.result,
        Some(super::Type::Object(_) | super::Type::Array(_, _))
    ) {
        return Err(invalid("reference target type required"));
    }
    if object == 0 {
        return Ok(true);
    }
    assignable(engine, &reference_descriptor(engine, object)?, target)
}
pub(super) fn assignable(
    engine: &mut Engine,
    mut source: &str,
    mut target: &str,
) -> Result<bool, Error> {
    loop {
        if source == target || target == "Ljava/lang/Object;" {
            return Ok(true);
        }
        if let Some(source_component) = source.strip_prefix('[') {
            if matches!(target, "Ljava/lang/Cloneable;" | "Ljava/io/Serializable;") {
                return Ok(true);
            }
            let Some(target_component) = target.strip_prefix('[') else {
                return Ok(false);
            };
            if source_component.starts_with(['L', '[']) && target_component.starts_with(['L', '['])
            {
                source = source_component;
                target = target_component;
                continue;
            }
            return Ok(source_component == target_component);
        }
        if target.starts_with('[') {
            return Ok(false);
        }
        return subtype(
            engine,
            &super::classes::name(source)?,
            &super::classes::name(target)?,
        );
    }
}
pub(super) fn subtype(engine: &mut Engine, source: &str, target: &str) -> Result<bool, Error> {
    super::archive::ensure_loaded(engine, target)?;
    Ok(matches!(
        visit(
            engine,
            source,
            Some(target),
            None,
            &mut HashSet::new(),
            &mut HashSet::new()
        )?,
        Outcome::Matched
    ))
}

enum Outcome {
    Complete,
    Matched,
    Failed(LinkFailure),
}

pub(super) enum LinkFailure {
    Missing {
        name: String,
        via: Option<(String, bool)>,
    },
    Incompatible(String),
}

impl std::fmt::Display for LinkFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incompatible(message) => f.write_str(message),
            Self::Missing { name, via } => {
                if let Some((child, interface)) = via {
                    let edge = if *interface { "interface" } else { "super" };
                    write!(f, "{child} --{edge}--> ")?;
                }
                write!(
                    f,
                    "{name} (no framework declaration or bound DEX definition)"
                )
            }
        }
    }
}

// FindClass requires all ancestors, without stopping at a matching type
// or initializing any class. Share cycle and resource limits with subtype.
pub(super) fn resolve_hierarchy(
    engine: &mut Engine,
    source: &str,
) -> Result<Option<LinkFailure>, Error> {
    match visit(
        engine,
        source,
        None,
        None,
        &mut HashSet::new(),
        &mut HashSet::new(),
    )? {
        Outcome::Failed(failure) => Ok(Some(failure)),
        Outcome::Complete => Ok(None),
        Outcome::Matched => unreachable!("no subtype target during resolution"),
    }
}

// Android 16 ART class_linker.cc:6665-6777,7321-7332. These are
// structural link checks. The VM does not yet synthesize each linkage error.
fn check_ancestor(
    engine: &Engine,
    child: &str,
    ancestor: &str,
    interface: bool,
) -> Result<Outcome, Error> {
    let flags = engine.java_methods.classes[ancestor]
        .definition
        .access_flags;
    if flags & 1 == 0 && !super::classes::same_package(child, ancestor) {
        return Err(invalid("inaccessible ancestor"));
    }
    if (flags & 0x200 != 0) != interface {
        let child = child.replace('/', ".");
        let ancestor = ancestor.replace('/', ".");
        return Ok(Outcome::Failed(LinkFailure::Incompatible(if interface {
            format!("Class {child} implements non-interface class {ancestor}")
        } else {
            format!("Superclass {ancestor} of {child} is an interface")
        })));
    }
    if !interface && flags & 0x10 != 0 {
        return Err(invalid("cannot extend a final class"));
    }
    Ok(Outcome::Complete)
}

fn visit(
    engine: &mut Engine,
    source: &str,
    target: Option<&str>,
    via: Option<(&str, bool)>,
    active: &mut HashSet<String>,
    visited: &mut HashSet<String>,
) -> Result<Outcome, Error> {
    if target == Some(source) {
        return Ok(Outcome::Matched);
    }
    if visited.contains(source) {
        return Ok(Outcome::Complete);
    }
    if active.len() >= 128 || visited.len() >= 4096 || !active.insert(source.into()) {
        return Err(invalid("cyclic or excessive reference type graph"));
    }
    let result = (|| {
        if !super::archive::load_if_present(engine, source)? {
            if target.is_some() {
                return Err(Error::JavaClassInitializationUnavailable(source.into()));
            }
            return Ok(Outcome::Failed(LinkFailure::Missing {
                name: source.into(),
                via: via.map(|(child, interface)| (child.into(), interface)),
            }));
        }
        let definition = engine.java_methods.classes[source].definition.clone();
        // Interface edges cannot contribute a superclass. Looking them up for
        // a concrete target can spuriously require unrelated SDK declarations.
        let include_interfaces = target.is_none_or(|name| {
            engine.java_methods.classes[name].definition.access_flags & 0x200 != 0
        });
        let interfaces = if include_interfaces {
            definition.interfaces.as_slice()
        } else {
            &[]
        };
        if target.is_none() {
            if definition.parent.is_none() != (source == "java/lang/Object") {
                return Err(invalid("only java.lang.Object may lack a superclass"));
            }
            if definition.access_flags & 0x200 != 0
                && definition.parent.as_deref() != Some("Ljava/lang/Object;")
            {
                return Err(invalid("interface superclass must be java.lang.Object"));
            }
        }
        let superclass = definition.parent.iter().map(|name| (name, false));
        for (descriptor, interface) in superclass.chain(interfaces.iter().map(|name| (name, true)))
        {
            let parent = super::classes::name(descriptor)?;
            let result = visit(
                engine,
                &parent,
                target,
                Some((source, interface)),
                active,
                visited,
            )?;
            if !matches!(result, Outcome::Complete) {
                return Ok(result);
            }
            if target.is_none() {
                let linked = check_ancestor(engine, source, &parent, interface)?;
                if !matches!(linked, Outcome::Complete) {
                    return Ok(linked);
                }
            }
        }
        Ok(Outcome::Complete)
    })();
    active.remove(source);
    visited.insert(source.into());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_vm_references_support_exact_object_and_real_interface_relations() {
        let mut engine = Engine::new().unwrap();
        let list =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/util/ArrayList;")
                .unwrap();
        for target in [
            "Ljava/util/ArrayList;",
            "Ljava/util/List;",
            "Ljava/util/Collection;",
            "Ljava/lang/Iterable;",
            "Ljava/util/RandomAccess;",
            "Ljava/lang/Object;",
        ] {
            assert!(reference(&mut engine, list, target).unwrap());
        }
        assert!(reference(&mut engine, list, "Ljava/lang/Cloneable;").unwrap());
        let object =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/lang/Object;").unwrap();
        assert!(!reference(&mut engine, object, "Ljava/util/List;").unwrap());
        let text = engine.new_string("hello").unwrap();
        assert!(reference(&mut engine, text, "Ljava/lang/String;").unwrap());
        let mirror = engine.intern_class("java/util/ArrayList").unwrap();
        assert!(reference(&mut engine, mirror, "Ljava/lang/Class;").unwrap());
        assert!(reference(&mut engine, 0, "Ljava/util/List;").unwrap());
        assert!(reference(&mut engine, 123, "Ljava/lang/Object;").is_err());
    }
    #[test]
    fn array_covariance_does_not_widen_primitive_components_or_allocate_inner_arrays() {
        let mut engine = Engine::new().unwrap();
        let arrays = [
            ("[I", "[J", false),
            ("[I", "Ljava/lang/Object;", true),
            ("[I", "Ljava/lang/Cloneable;", true),
            ("[I", "Ljava/io/Serializable;", true),
            ("[[I", "[Ljava/lang/Object;", true),
            ("[[I", "[[J", false),
            ("[Ljava/util/ArrayList;", "[Ljava/util/List;", true),
            ("[Ljava/util/List;", "[Ljava/util/ArrayList;", false),
        ];
        for (source, target, expected) in arrays {
            let object = super::super::arrays::allocate(&mut engine, "Caller", source, 0).unwrap();
            assert_eq!(reference(&mut engine, object, target).unwrap(), expected);
        }
        let deep = format!("{}I", "[".repeat(255));
        let object = super::super::arrays::allocate(&mut engine, "Caller", &deep, 0).unwrap();
        assert!(!reference(&mut engine, object, &format!("{}J", "[".repeat(255))).unwrap());
        assert!(reference(
            &mut engine,
            object,
            &format!("{}Ljava/lang/Object;", "[".repeat(254))
        )
        .unwrap());
        assert_eq!(
            engine.java_methods.classes["java/util/ArrayList"].state,
            super::super::classes::State::Uninitialized
        );
    }
    #[test]
    fn missing_and_cyclic_hierarchies_fail_instead_of_guessing_false() {
        let mut engine = Engine::new().unwrap();
        let definition = droidvm_apk::dex::Class {
            name: "LCycle;".into(),
            parent: Some("LCycle;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        };
        engine.java_methods.classes.insert(
            "Cycle".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
        assert!(subtype(&mut engine, "Cycle", "java/util/List").is_err());
        assert!(subtype(&mut engine, "Missing", "java/util/List").is_err());
    }
}
