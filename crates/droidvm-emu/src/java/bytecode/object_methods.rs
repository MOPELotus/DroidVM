//! Object.toString uses the virtual hashCode, including inherited DEX overrides.
use super::{execute_entry, native_virtual, Register, Returned};
use crate::java::{
    assignability, bootstrap, class_queries, classes, constructors, is_throwable, linking,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OBJECT: &str = "java/lang/Object";

enum Implementation {
    Default,
    Dex(String, usize),
    Unsupported,
}

fn resolve(e: &mut Engine, id: u64, name: &str, descriptor: &str) -> Result<Implementation, Error> {
    let Some(instance) = e.java_instances.values.get(&id) else {
        return Ok(Implementation::Unsupported);
    };
    let mut class = instance.class.clone();
    bootstrap::validate_object(e)?;
    let target = MemberReference {
        owner: "Ljava/lang/Object;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let (owner, index) =
        linking::virtual_method(e, OBJECT, &target, id, linking::Dispatch::Virtual)?;
    // Resolution loaded the full chain. A missing declaration in a synthetic
    // class without either DEX metadata or a pinned shape proves nothing.
    while class != OBJECT {
        let entry = &e.java_methods.classes[&class];
        if entry.source.is_none() && entry.bootstrap_shape.is_none() {
            return Ok(Implementation::Unsupported);
        }
        let Some(parent) = entry.definition.parent.as_deref() else {
            return Ok(Implementation::Unsupported);
        };
        class = classes::name(parent)?;
    }
    if owner == OBJECT {
        Ok(Implementation::Default)
    } else if e.java_methods.classes[&owner].source.is_some() {
        Ok(Implementation::Dex(owner, index))
    } else {
        Ok(Implementation::Unsupported)
    }
}

// String.valueOf and Object.toString may re-enter the guest interpreter.
fn invoke(e: &mut Engine, id: u64, owner: String, index: usize) -> Result<Returned, Error> {
    if e.java_methods.execution_depth >= 32 {
        return Err(Error::JavaLinkingUnavailable(
            "nested Object method depth exceeded".into(),
        ));
    }
    let frame = native_virtual::resolved_frame(e, owner, index, &[Register::Reference(id)])?;
    execute_entry(frame, Some(e))
}

pub(super) fn hash_code(e: &mut Engine, id: u64) -> Result<Option<u32>, Error> {
    if crate::java::types::is_mirror(e, id) {
        bootstrap::validate_object(e)?;
        return e.class_identity_hash(id).map(Some);
    }
    match resolve(e, id, "hashCode", "()I")? {
        Implementation::Default => e.managed_identity_hash(id).map(Some),
        Implementation::Dex(owner, index) => match invoke(e, id, owner, index)? {
            Returned::Word(hash) => Ok(Some(hash)),
            _ => Err(Error::InvalidJavaMethod(
                "hashCode did not return an int".into(),
            )),
        },
        Implementation::Unsupported => Ok(None),
    }
}

pub(in crate::java) fn object_text(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let descriptor = assignability::reference_descriptor(e, id)?;
    if descriptor == "Ljava/lang/Class;" {
        return class_queries::mirror_text(e, id);
    }
    let unsupported = || {
        Error::JavaLinkingUnavailable(format!(
            "unresolved Object.toString implementation for {descriptor}"
        ))
    };
    match resolve(e, id, "toString", "()Ljava/lang/String;")? {
        Implementation::Default => {
            let name = e.java_instances.values[&id].class.replace('/', ".");
            let hash = hash_code(e, id)?.ok_or_else(unsupported)?;
            e.new_string(&format!("{name}@{hash:x}"))
        }
        Implementation::Dex(owner, index) => match invoke(e, id, owner, index)? {
            Returned::Reference(text) if text == 0 || crate::strings::is_string(e, text) => {
                Ok(text)
            }
            _ => Err(Error::InvalidJavaMethod(
                "toString did not return a String".into(),
            )),
        },
        Implementation::Unsupported if is_throwable(e, id)? => {
            constructors::throwable::to_string(e, id)
        }
        Implementation::Unsupported => Err(unsupported()),
    }
}

#[test]
fn altered_root_hash_declaration_blocks_both_defaults() {
    let mut e = Engine::new().unwrap();
    let id = bootstrap::new_default(&mut e, OBJECT, "Ljava/lang/Object;").unwrap();
    let root = e.java_methods.classes.get_mut(OBJECT).unwrap();
    std::sync::Arc::make_mut(&mut root.definition)
        .methods
        .iter_mut()
        .find(|m| m.name == "hashCode")
        .unwrap()
        .access_flags |= 8;
    for error in [
        hash_code(&mut e, id).unwrap_err(),
        object_text(&mut e, id).unwrap_err(),
    ] {
        assert!(
            matches!(error, Error::InvalidJavaMethod(message) if message == "untrusted Object declaration")
        );
    }
}
