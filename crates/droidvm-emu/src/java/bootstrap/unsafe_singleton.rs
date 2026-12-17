//! Android 16 ARM64 bootstrap path for `jdk.internal.misc.Unsafe`.
//! Evidence and limits are recorded in `profiles/android-36/unsafe-bootstrap.json`.
use crate::java::{
    classes::{self, State},
    constructors,
    fields::{self, Operand},
    instances::{self, Construction},
    types,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "jdk/internal/misc/Unsafe";
const DESCRIPTOR: &str = "Ljdk/internal/misc/Unsafe;";
const ADDRESS_SIZE: u32 = 8; // sizeof(void*) in the AArch64 guest
const ARRAY_TYPES: [(&str, &str); 9] = [
    ("BOOLEAN", "[Z"),
    ("BYTE", "[B"),
    ("SHORT", "[S"),
    ("CHAR", "[C"),
    ("INT", "[I"),
    ("LONG", "[J"),
    ("FLOAT", "[F"),
    ("DOUBLE", "[D"),
    ("OBJECT", "[Ljava/lang/Object;"),
];

fn field(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: DESCRIPTOR.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

// Resolve the array Class literal and the immediate Class.getComponentType()
// mirror without allocating array storage or initializing the component class.
pub(super) fn layout(
    engine: &mut Engine,
    caller: &str,
    descriptor: &str,
) -> Result<(u32, u32), Error> {
    let component = descriptor.strip_prefix('[').ok_or_else(|| {
        Error::InvalidJavaType("Unsafe array layout requires an array class".into())
    })?;
    types::resolve(engine, caller, descriptor)?;
    types::resolve(engine, caller, component)?;
    // ART Primitive::ComponentSize uses compressed heap references. The
    // emulator's host-side reference storage and native pointer width differ.
    let scale = match component {
        "Z" | "B" => 1,
        "S" | "C" => 2,
        "I" | "F" => 4,
        "J" | "D" => 8,
        s if s.starts_with(['L', '[']) => 4,
        _ => return Err(Error::InvalidJavaType("invalid array component".into())),
    };
    Ok((12_u32.next_multiple_of(scale), scale))
}

fn boot_class(engine: &Engine, name: &str) -> bool {
    super::owns(name)
        && engine.java_methods.classes.get(name).is_some_and(|class| {
            class.source.is_none()
                && (class.bootstrap_shape.is_some() || name == "java/lang/Object")
                && class.definition.name == format!("L{name};")
        })
}

pub(super) fn initialize(engine: &mut Engine) -> Result<(), Error> {
    if !boot_class(engine, OWNER)
        || engine.java_methods.classes[OWNER].state != State::Initializing(engine.current_tid)
    {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    let singleton = instances::allocate(engine, OWNER, DESCRIPTOR)?;
    constructors::bootstrap(engine, singleton, OWNER, &[])?;
    for name in ["THE_ONE", "theUnsafe"] {
        fields::write(
            engine,
            OWNER,
            "<clinit>",
            &field(name, DESCRIPTOR),
            2,
            Operand::Reference(singleton),
        )?;
    }
    // Source order matters if a dependency fails partway through initialization.
    for suffix in ["BASE_OFFSET", "INDEX_SCALE"] {
        for (name, descriptor) in ARRAY_TYPES {
            let (base, scale) = layout(engine, OWNER, descriptor)?;
            let value = if suffix == "BASE_OFFSET" { base } else { scale };
            fields::write(
                engine,
                OWNER,
                "<clinit>",
                &field(&format!("ARRAY_{name}_{suffix}"), "I"),
                0,
                Operand::Word(value),
            )?;
        }
    }
    fields::write(
        engine,
        OWNER,
        "<clinit>",
        &field("ADDRESS_SIZE", "I"),
        0,
        Operand::Word(ADDRESS_SIZE),
    )
}

/// Specialize `getUnsafe` only for a direct call with a known managed caller.
/// A missing caller name cannot establish the native-only stack case.
pub(super) fn get(engine: &mut Engine, caller: &str) -> Result<u64, Error> {
    if !boot_class(engine, OWNER) {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    classes::initialize_engine(engine, OWNER, engine.current_tid)?;
    if !engine.java_methods.classes.contains_key(caller) {
        return Err(Error::JavaLinkingUnavailable(
            "Unsafe.getUnsafe requires a known managed caller".into(),
        ));
    }
    if !boot_class(engine, caller) {
        return Err(Error::InvalidJavaMethod(
            "java.lang.SecurityException: Unsafe access denied (exception delivery unavailable)"
                .into(),
        ));
    }
    let Operand::Reference(object) = fields::read(engine, OWNER, &field("THE_ONE", DESCRIPTOR), 2)?
    else {
        return Err(Error::InvalidJavaField(
            "invalid Unsafe singleton field".into(),
        ));
    };
    if !engine
        .java_instances
        .values
        .get(&object)
        .is_some_and(|instance| {
            instance.class == OWNER && instance.construction == Construction::Complete
        })
    {
        return Err(Error::InvalidJavaObject(
            "Unsafe singleton is not constructed".into(),
        ));
    }
    Ok(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{source::Source, values::Value};
    use std::sync::Arc;
    const CALLER: &str = "java/lang/invoke/VarHandle";

    #[test]
    fn singleton_aliases_share_one_constructed_object_across_calls() {
        let mut engine = Engine::new().unwrap();
        assert!(initialize(&mut engine).is_err());
        let object = get(&mut engine, CALLER).unwrap();
        let class = &engine.java_methods.classes[OWNER];
        assert_eq!(class.state, State::Initialized);
        assert_eq!(class.fields.len(), 22);
        for alias in ["THE_ONE", "theUnsafe"] {
            assert_eq!(
                class.fields[&(alias.into(), DESCRIPTOR.into())],
                Value::Reference(object)
            );
        }
        let instance = &engine.java_instances.values[&object];
        assert_eq!(instance.class, OWNER);
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains(OWNER));
        assert_eq!(
            engine.java_methods.classes[CALLER].state,
            State::Uninitialized
        );
        let cursor = engine.objects.next;
        assert_eq!(get(&mut engine, "java/lang/Object").unwrap(), object);
        assert_eq!(get(&mut engine, CALLER).unwrap(), object);
        assert_eq!(engine.objects.next, cursor);
        assert!(engine.java_methods.ids.is_empty());
    }

    #[test]
    fn array_constants_use_art_heap_widths_and_native_addresses_use_guest_pointer_width() {
        let mut engine = Engine::new().unwrap();
        classes::initialize_engine(&mut engine, OWNER, 1).unwrap();
        let fields = &engine.java_methods.classes[OWNER].fields;
        for (name, offset, scale) in [
            ("BOOLEAN", 12, 1),
            ("BYTE", 12, 1),
            ("SHORT", 12, 2),
            ("CHAR", 12, 2),
            ("INT", 12, 4),
            ("LONG", 16, 8),
            ("FLOAT", 12, 4),
            ("DOUBLE", 16, 8),
            ("OBJECT", 12, 4),
        ] {
            assert_eq!(
                fields[&(format!("ARRAY_{name}_BASE_OFFSET"), "I".into())],
                Value::Int(offset)
            );
            assert_eq!(
                fields[&(format!("ARRAY_{name}_INDEX_SCALE"), "I".into())],
                Value::Int(scale)
            );
        }
        assert_eq!(
            fields[&("INVALID_FIELD_OFFSET".into(), "I".into())],
            Value::Int(-1)
        );
        assert_eq!(fields[&("ADDRESS_SIZE".into(), "I".into())], Value::Int(8));
        assert_eq!(engine.java_methods.primitive_classes.len(), 8);
        for (_, descriptor) in ARRAY_TYPES {
            assert!(engine.classes.contains_key(descriptor));
        }
        assert_eq!(layout(&mut engine, OWNER, "[[D").unwrap(), (12, 4));
        assert!(layout(&mut engine, OWNER, "Ljava/lang/Object;").is_err());
        assert!(layout(&mut engine, OWNER, "[V").is_err());
    }

    #[test]
    fn access_requires_a_known_bootstrap_definition_even_for_java_names() {
        let mut engine = Engine::new().unwrap();
        for name in ["", "unknown/Caller", "java/lang/invoke/Missing"] {
            assert!(matches!(
                get(&mut engine, name),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        let source = Arc::new(
            Source::from_bytes("classes.dex".into(), crate::java::tests::minimal_dex()).unwrap(),
        );
        let definition = source
            .dex()
            .unwrap()
            .class("Ltest/Class;")
            .unwrap()
            .unwrap();
        let mut app = classes::RuntimeClass::new(definition).unwrap();
        app.source = Some(Arc::clone(&source));
        engine.java_methods.classes.insert("test/Class".into(), app);
        assert!(
            matches!(get(&mut engine, "test/Class"), Err(Error::InvalidJavaMethod(reason)) if reason.contains("SecurityException"))
        );
        assert_eq!(
            engine.java_methods.classes["test/Class"].state,
            State::Uninitialized
        );
        // Simulate inconsistent provenance on a registered bootstrap name.
        engine.java_methods.classes.get_mut(CALLER).unwrap().source = Some(source);
        assert!(
            matches!(get(&mut engine, CALLER), Err(Error::InvalidJavaMethod(reason)) if reason.contains("SecurityException"))
        );
        assert!(get(&mut engine, "java/lang/Object").is_ok());
    }

    #[test]
    fn get_respects_other_thread_initialization_and_does_not_publish_a_handle_early() {
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes.get_mut(OWNER).unwrap().state = State::Initializing(2);
        let cursor = engine.objects.next;
        assert!(matches!(
            get(&mut engine, CALLER),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(
            engine.java_methods.classes[OWNER].fields[&("THE_ONE".into(), DESCRIPTOR.into())],
            Value::Reference(0)
        );
    }
}
