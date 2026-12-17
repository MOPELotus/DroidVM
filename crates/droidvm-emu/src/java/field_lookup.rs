//! Source-level resolution for a full-privilege, caller-sensitive
//! `MethodHandles.lookup().findVarHandle(...)` on an instance field.
//! This does not construct a `Lookup`, a `VarHandle`, or a Java throwable.
use super::{
    archive, assignability, bootstrap,
    classes::{self, same_package},
    types,
};
use crate::{Engine, Error};
use std::collections::HashSet;

const PUBLIC: u32 = 1;
const PRIVATE: u32 = 2;
const PROTECTED: u32 = 4;
const STATIC: u32 = 8;
const FINAL: u32 = 16;
const INTERFACE: u32 = 0x200;

#[derive(Debug)]
pub(super) enum Failure {
    NullPointer,
    NoSuchField,
    IllegalAccess,
    IllegalArgument,
    Runtime(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Runtime(error)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Resolved {
    pub(super) owner: String,
    pub(super) name: String,
    pub(super) descriptor: String,
    pub(super) access_flags: u32,
    pub(super) coordinate: u64,
    pub(super) var_type: u64,
    pub(super) access_modes: u32,
}

// Android 16 MethodHandles.java:729. The two loaders represented by this
// runtime are the registered bootstrap definitions and the single APK.
pub(super) fn check_caller(caller: &str) -> Result<(), Failure> {
    if caller.starts_with("java/lang/invoke/") {
        return Err(Failure::IllegalArgument);
    }
    if bootstrap::owns(caller) {
        let java = caller.starts_with("java/")
            && !caller.starts_with("java/io/ObjectStreamClass")
            && !caller.starts_with("java/util/concurrent/")
            && !caller.starts_with("java/util/stream/")
            && !matches!(
                caller,
                "java/lang/Daemons$FinalizerWatchdogDaemon"
                    | "java/lang/runtime/ObjectMethods"
                    | "java/lang/Thread"
                    | "java/util/HashMap"
                    | "java/util/HashSet"
                    | "java/util/WeakHashMap"
                    | "java/lang/runtime/SwitchBootstraps"
            );
        let sun = caller.starts_with("sun/")
            && !caller.starts_with("sun/invoke/")
            && caller != "sun/reflect/ReflectionFactory";
        if java || sun {
            return Err(Failure::IllegalArgument);
        }
    }
    Ok(())
}

// Access mode ordinals are deliberately inlined on Android to avoid a
// circular dependency through AccessMode, Enum, ClassValue and AtomicInteger.
fn aligned_mask(descriptor: &str, flags: u32) -> u32 {
    if flags & FINAL != 0 {
        return 0x55;
    }
    match descriptor {
        "B" | "S" | "C" | "I" | "J" => 0x7fff_ffff,
        "F" | "D" => 0x003f_ffff,
        "Z" => 0x7fc7_ffff,
        _ => 0x0007_ffff,
    }
}

fn find(engine: &mut Engine, receiver: &str, name: &str) -> Result<(String, String, u32), Failure> {
    let mut owner = receiver.to_owned();
    let mut seen = HashSet::new();
    loop {
        if seen.len() >= 256 || !seen.insert(owner.clone()) {
            return Err(
                Error::InvalidJavaField("cyclic or excessive field hierarchy".into()).into(),
            );
        }
        archive::ensure_loaded(engine, &owner)?;
        let def = &engine.java_methods.classes[&owner].definition;
        let mut matches = def.fields.iter().filter(|f| f.name == name);
        if let Some(field) = matches.next() {
            if matches.next().is_some() {
                return Err(
                    Error::JavaLinkingUnavailable("ambiguous same-name DEX fields".into()).into(),
                );
            }
            if field.is_static != (field.access_flags & STATIC != 0) || field.descriptor == "V" {
                return Err(Error::InvalidJavaField("invalid declared field".into()).into());
            }
            return Ok((owner, field.descriptor.clone(), field.access_flags));
        }
        // Class.getSuperclass() returns null for interfaces, regardless of
        // how a DEX records their implicit Object supertype.
        if def.access_flags & INTERFACE != 0 {
            return Err(Failure::NoSuchField);
        }
        let parent = def.parent.as_deref().ok_or(Failure::NoSuchField)?;
        owner = classes::name(parent)?;
    }
}

// VerifyAccess.java:90,170,286. Full lookup modes are 15. Android disables
// nestmate access. Static fields are rejected even if accessible.
fn check_access(
    engine: &mut Engine,
    caller: &str,
    receiver: &str,
    owner: &str,
    flags: u32,
) -> Result<(), Failure> {
    if engine.java_methods.classes[receiver]
        .definition
        .access_flags
        & PUBLIC
        == 0
        && !same_package(caller, receiver)
    {
        return Err(Failure::IllegalAccess);
    }
    let accessible = match flags & (PUBLIC | PRIVATE | PROTECTED) {
        PUBLIC => true,
        PRIVATE => caller == owner,
        0 => same_package(caller, owner),
        PROTECTED => {
            same_package(caller, owner)
                || (engine.java_methods.classes[caller].definition.access_flags & INTERFACE == 0
                    && assignability::subtype(engine, caller, owner)?)
        }
        _ => return Err(Error::InvalidJavaField("conflicting access modifiers".into()).into()),
    };
    if !accessible || flags & STATIC != 0 {
        return Err(Failure::IllegalAccess);
    }
    Ok(())
}

// Reflection compares Class objects already supplied by the caller. It
// does not perform a second DEX const-class visibility check on those types.
// Resolve in the component's own package while preserving canonical mirrors.
fn mirror(engine: &mut Engine, descriptor: &str) -> Result<u64, Error> {
    let parsed = super::Descriptor::parse(&format!("(){descriptor}"))?;
    let mut ty = parsed.result.as_ref();
    while let Some(super::Type::Array(_, component)) = ty {
        ty = Some(component);
    }
    let scope = match ty {
        Some(super::Type::Object(name)) => name.as_str(),
        _ => "",
    };
    types::resolve(engine, scope, descriptor)
}

pub(super) fn resolve(
    engine: &mut Engine,
    caller: &str,
    receiver: &str,
    name: &str,
    descriptor: &str,
) -> Result<Resolved, Failure> {
    resolve_nullable(engine, caller, Some(receiver), Some(name), Some(descriptor))
}

pub(super) fn resolve_nullable(
    engine: &mut Engine,
    caller: &str,
    receiver: Option<&str>,
    name: Option<&str>,
    descriptor: Option<&str>,
) -> Result<Resolved, Failure> {
    archive::ensure_loaded(engine, caller)?;
    check_caller(caller)?;
    let receiver = receiver.ok_or(Failure::NullPointer)?;
    let name = name.ok_or(Failure::NullPointer)?;
    let (owner, declared, flags) = find(engine, receiver, name)?;
    // Search stops at the first declaration. The Android implementation
    // compares field.getType() by identity, including when type is null.
    let var_type = mirror(engine, &declared)?;
    let requested = descriptor.ok_or(Failure::NoSuchField)?;
    if var_type != mirror(engine, requested)? {
        return Err(Failure::NoSuchField);
    }
    check_access(engine, caller, receiver, &owner, flags)?;
    let coordinate = engine.intern_class(&owner)?;
    Ok(Resolved {
        access_modes: aligned_mask(&declared, flags),
        coordinate,
        var_type,
        owner,
        name: name.into(),
        descriptor: declared,
        access_flags: flags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes::{RuntimeClass, State};
    use droidvm_apk::dex::{Class, Field, InitialValue};

    fn install(e: &mut Engine, name: &str, parent: &str, flags: u32, fields: &[(&str, &str, u32)]) {
        let class = Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: flags,
            static_values_offset: 0,
            methods: vec![],
            fields: fields
                .iter()
                .map(|&(name, desc, access)| Field {
                    name: name.into(),
                    descriptor: desc.into(),
                    access_flags: access,
                    is_static: access & STATIC != 0,
                    initial_value: (access & STATIC != 0).then_some(InitialValue::Int(0)),
                    initial_value_explicit: false,
                })
                .collect(),
        };
        e.java_methods
            .classes
            .insert(name.into(), RuntimeClass::new(class).unwrap());
    }
    const BASE: &str = "p/Base";
    const SUB: &str = "q/Sub";
    const OTHER: &str = "q/Other";
    const OBJECT: &str = "java/lang/Object";
    fn fixture() -> Engine {
        let mut e = Engine::new().unwrap();
        install(
            &mut e,
            BASE,
            OBJECT,
            PUBLIC,
            &[
                ("value", "I", PRIVATE | 0x40),
                ("x", "I", PUBLIC),
                ("z", "I", STATIC | PUBLIC),
                ("pkg", "I", 0),
                ("pp", "I", PROTECTED),
                ("f", "Ljava/lang/Object;", PUBLIC | FINAL),
            ],
        );
        install(&mut e, SUB, BASE, PUBLIC, &[("x", "J", PRIVATE)]);
        install(&mut e, OTHER, OBJECT, PUBLIC, &[]);
        e
    }

    #[test]
    fn mirrors_and_declaring_coordinate_do_not_trigger_initialization_or_jni_ids() {
        let mut e = fixture();
        let value = resolve(&mut e, BASE, BASE, "value", "I").unwrap();
        assert_eq!(value.owner, BASE);
        assert_eq!(value.name, "value");
        assert_eq!(value.descriptor, "I");
        assert_eq!(value.access_flags, 0x42);
        assert_eq!(value.access_modes, 0x7fff_ffff);
        assert_eq!(value.var_type, types::resolve(&mut e, BASE, "I").unwrap());
        let f = resolve(&mut e, OTHER, SUB, "f", "Ljava/lang/Object;").unwrap();
        assert_eq!(f.coordinate, e.intern_class(BASE).unwrap());
        assert_eq!(f.var_type, e.intern_class(OBJECT).unwrap());
        assert_eq!(f.access_modes, 0x55);
        assert!(e.java_methods.field_ids.is_empty());
        for class in [BASE, SUB, OTHER, OBJECT] {
            assert_eq!(e.java_methods.classes[class].state, State::Uninitialized);
        }
    }

    #[test]
    fn shadowing_does_not_skip_wrong_type_or_inaccessible_field() {
        let mut e = fixture();
        assert!(matches!(
            resolve(&mut e, OTHER, SUB, "x", "I"),
            Err(Failure::NoSuchField)
        ));
        assert!(matches!(
            resolve(&mut e, OTHER, SUB, "x", "J"),
            Err(Failure::IllegalAccess)
        ));
        assert!(matches!(
            resolve(&mut e, SUB, SUB, "z", "I"),
            Err(Failure::IllegalAccess)
        ));
        assert!(matches!(
            resolve(&mut e, SUB, BASE, "value", "I"),
            Err(Failure::IllegalAccess)
        ));
        assert!(matches!(
            resolve(&mut e, OTHER, SUB, "pkg", "I"),
            Err(Failure::IllegalAccess)
        ));
        assert!(resolve(&mut e, SUB, SUB, "pp", "I").is_ok());
        assert!(matches!(
            resolve(&mut e, OTHER, SUB, "pp", "I"),
            Err(Failure::IllegalAccess)
        ));
        install(&mut e, "p/Peer", OBJECT, PUBLIC, &[]);
        assert!(resolve(&mut e, "p/Peer", BASE, "pkg", "I").is_ok());
        install(&mut e, "p/Hidden", BASE, 0, &[]);
        assert!(matches!(
            resolve(&mut e, OTHER, "p/Hidden", "x", "I"),
            Err(Failure::IllegalAccess)
        ));
    }

    #[test]
    fn nulls_and_vm_failures_are_not_reported_as_missing_fields() {
        let mut e = fixture();
        assert!(matches!(
            resolve_nullable(&mut e, BASE, None, Some("value"), Some("I")),
            Err(Failure::NullPointer)
        ));
        assert!(matches!(
            resolve_nullable(&mut e, BASE, Some(BASE), None, Some("I")),
            Err(Failure::NullPointer)
        ));
        assert!(matches!(
            resolve_nullable(&mut e, BASE, Some(BASE), Some("value"), None),
            Err(Failure::NoSuchField)
        ));
        assert!(matches!(
            resolve(&mut e, BASE, BASE, "absent", "I"),
            Err(Failure::NoSuchField)
        ));
        assert!(matches!(
            resolve(&mut e, BASE, "unknown/Owner", "value", "I"),
            Err(Failure::Runtime(Error::JavaClassInitializationUnavailable(
                _
            )))
        ));
        install(&mut e, "p/Cycle", "p/Cycle", PUBLIC, &[]);
        assert!(matches!(
            resolve(&mut e, BASE, "p/Cycle", "x", "I"),
            Err(Failure::Runtime(Error::InvalidJavaField(_)))
        ));
    }

    #[test]
    fn caller_guard_uses_loader_identity_and_not_just_package_names() {
        let mut e = fixture();
        assert!(matches!(
            resolve(&mut e, OBJECT, BASE, "x", "I"),
            Err(Failure::IllegalArgument)
        ));
        install(&mut e, "java/lang/App", OBJECT, PUBLIC, &[]);
        assert!(resolve(&mut e, "java/lang/App", BASE, "x", "I").is_ok());
        assert!(!same_package(OBJECT, "java/lang/App"));
        assert!(matches!(
            check_caller("java/lang/invoke/Private"),
            Err(Failure::IllegalArgument)
        ));
        assert!(check_caller("java/util/concurrent/atomic/AtomicBoolean").is_ok());
    }

    #[test]
    fn aligned_modes_follow_field_type_and_final_flag() {
        for (descriptor, mask) in [
            ("Ljava/lang/Object;", 0x0007_ffff),
            ("[I", 0x0007_ffff),
            ("B", 0x7fff_ffff),
            ("S", 0x7fff_ffff),
            ("C", 0x7fff_ffff),
            ("I", 0x7fff_ffff),
            ("J", 0x7fff_ffff),
            ("F", 0x003f_ffff),
            ("D", 0x003f_ffff),
            ("Z", 0x7fc7_ffff),
        ] {
            assert_eq!(aligned_mask(descriptor, PRIVATE), mask);
            assert_eq!(aligned_mask(descriptor, PUBLIC | FINAL), 0x55);
        }
    }
}
