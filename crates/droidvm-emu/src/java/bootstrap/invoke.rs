//! Direct semantic execution of the Android 16 Lookup bootstrap path.
//! Constructors and methods in the immutable String mapping are represented
//! by their declaring types and signatures. No raw ART pointers are exposed.
use super::super::{
    classes::{self, State},
    constructors,
    fields::{self, Operand},
    instances, string_factories, types,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) const LOOKUP: &str = "java/lang/invoke/MethodHandles$Lookup";
const LOOKUP_DESC: &str = "Ljava/lang/invoke/MethodHandles$Lookup;";
const MAP: &str = "Ljava/util/Map;";
const CLASS: &str = "Ljava/lang/Class;";
const HASH_MAP: &str = "java/util/HashMap";
const WRAPPER: &str = "java/util/Collections$UnmodifiableMap";

fn invalid(message: &str) -> Error {
    Error::JavaLinkingUnavailable(message.into())
}

fn publish(
    engine: &mut Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
    id: u64,
) -> Result<(), Error> {
    if engine.java_methods.classes[owner].state != State::Initializing(engine.current_tid)
        || id == 0
    {
        return Err(invalid("static bootstrap publication outside initializer"));
    }
    fields::write(
        engine,
        owner,
        "<clinit>",
        &MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: descriptor.into(),
        },
        2,
        Operand::Reference(id),
    )
}

fn new_lookup(engine: &mut Engine, caller: &str, modes: i32) -> Result<u64, Error> {
    let class = types::resolve(engine, caller, &format!("L{caller};"))?;
    let object = instances::allocate(engine, LOOKUP, LOOKUP_DESC)?;
    constructors::bootstrap(
        engine,
        object,
        LOOKUP,
        &[
            ("lookupClass", CLASS, Value::Reference(class)),
            ("allowedModes", "I", Value::Int(modes)),
        ],
    )?;
    Ok(object)
}

fn build_mapping(engine: &mut Engine) -> Result<u64, Error> {
    // Class.forName is deliberate here: declaration lookup alone does not
    // initialize Constructor in a VM without a prebuilt system image.
    classes::initialize_engine(engine, "java/lang/reflect/Constructor", engine.current_tid)?;
    let backing = instances::allocate(engine, LOOKUP, "Ljava/util/HashMap;")?;
    let load_factor = engine.java_methods.classes[HASH_MAP]
        .fields
        .get(&("DEFAULT_LOAD_FACTOR".into(), "F".into()))
        .cloned()
        .ok_or_else(|| invalid("missing HashMap load factor"))?;
    constructors::bootstrap(
        engine,
        backing,
        HASH_MAP,
        &[("loadFactor", "F", load_factor)],
    )?;
    classes::initialize_engine(engine, "java/util/Arrays", engine.current_tid)?;
    classes::initialize_engine(engine, "java/util/Arrays$ArrayList", engine.current_tid)?;
    classes::initialize_engine(engine, "java/util/Objects", engine.current_tid)?;
    let mapping = string_factories::build()?.bind(engine)?;
    let size = i32::try_from(mapping.len()).map_err(|_| invalid("oversized factory mapping"))?;
    let instance = engine.java_instances.values.get_mut(&backing).unwrap();
    for name in ["size", "modCount"] {
        let field = instance
            .fields
            .get_mut(&(HASH_MAP.into(), name.into(), "I".into()))
            .ok_or_else(|| invalid("missing HashMap count field"))?;
        *field = Value::Int(size);
    }
    // The VM stores entries as typed member identities. Refuse a raw read of
    // the unmaterialized Java bucket array or its physical resize threshold.
    for (field, descriptor) in [("table", "[Ljava/util/HashMap$Node;"), ("threshold", "I")] {
        instance
            .fields
            .remove(&(HASH_MAP.into(), field.into(), descriptor.into()));
    }
    engine
        .java_methods
        .string_factories
        .insert(backing, mapping);
    classes::initialize_engine(engine, "java/util/Collections", engine.current_tid)?;
    let wrapper = instances::allocate(engine, "java/util/Collections", &format!("L{WRAPPER};"))?;
    constructors::bootstrap(
        engine,
        wrapper,
        WRAPPER,
        &[("m", MAP, Value::Reference(backing))],
    )?;
    Ok(wrapper)
}

pub(super) fn initialize_lookup(engine: &mut Engine) -> Result<(), Error> {
    for (name, mode) in [("PUBLIC_LOOKUP", 1), ("IMPL_LOOKUP", 15)] {
        let object = new_lookup(engine, "java/lang/Object", mode)?;
        publish(engine, LOOKUP, name, LOOKUP_DESC, object)?;
    }
    let wrapper = build_mapping(engine)?;
    publish(engine, LOOKUP, "STRING_TO_STRING_FACTORY", MAP, wrapper)
}

const ATOMIC_REF: &str = "java/util/concurrent/atomic/AtomicReference";
const ATOMIC_INT: &str = "java/util/concurrent/atomic/AtomicInteger";
const ATOMIC: &str = "java/util/concurrent/atomic/AtomicBoolean";
const HANDLE: &str = "java/lang/invoke/FieldVarHandle";
const VAR_DESC: &str = "Ljava/lang/invoke/VarHandle;";

fn lookup_failure(owner: &str, failure: super::super::field_lookup::Failure) -> Error {
    use super::super::field_lookup::Failure;
    // Java throwables are not yet executable. Preserve the cause and
    // distinguish a reflective failure from an unsupported runtime feature.
    match failure {
        Failure::Runtime(error) => error,
        Failure::IllegalAccess => invalid(&format!(
            "{owner}.<clinit>: ExceptionInInitializerError(IllegalAccessException)"
        )),
        Failure::NoSuchField => invalid(&format!(
            "{owner}.<clinit>: ExceptionInInitializerError(NoSuchFieldException)"
        )),
        Failure::IllegalArgument => invalid("MethodHandles.lookup: IllegalArgumentException"),
        Failure::NullPointer => invalid("Lookup.findVarHandle: NullPointerException"),
    }
}

pub(super) fn caller_lookup(engine: &mut Engine, caller: &str) -> Result<u64, Error> {
    classes::initialize_engine(engine, "java/lang/invoke/MethodHandles", engine.current_tid)?;
    classes::initialize_engine(engine, LOOKUP, engine.current_tid)?;
    super::super::field_lookup::check_caller(caller).map_err(|err| lookup_failure(caller, err))?;
    new_lookup(engine, caller, 15)
}

pub(super) fn find_field_handle(
    engine: &mut Engine,
    lookup: u64,
    receiver: &str,
    name: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    // Capabilities come from the constructed lookup, never from the receiver.
    let object = engine
        .java_instances
        .values
        .get(&lookup)
        .filter(|o| o.class == LOOKUP && o.construction == instances::Construction::Complete)
        .ok_or_else(|| invalid("missing constructed Lookup"))?;
    if object
        .fields
        .get(&(LOOKUP.into(), "allowedModes".into(), "I".into()))
        != Some(&Value::Int(15))
    {
        return Err(invalid("only full caller Lookup is supported"));
    }
    let Some(Value::Reference(mirror)) =
        object
            .fields
            .get(&(LOOKUP.into(), "lookupClass".into(), CLASS.into()))
    else {
        return Err(invalid("missing lookupClass"));
    };
    let caller = engine
        .classes
        .iter()
        .find_map(|(class, id)| (id == mirror).then(|| class.clone()))
        .ok_or_else(|| invalid("unregistered Lookup class mirror"))?;
    let resolved = super::super::field_lookup::resolve(engine, &caller, receiver, name, descriptor)
        .map_err(|err| lookup_failure(&caller, err))?;
    let object = instances::allocate(engine, LOOKUP, &format!("L{HANDLE};"))?;
    constructors::construct_field_handle(engine, object, resolved)?;
    Ok(object)
}

pub(super) fn initialize_atomic(engine: &mut Engine, owner: &str) -> Result<(), Error> {
    // The bootstrap dispatcher is executing the selected <clinit> on this
    // thread. This is the caller of lookup(), not the Rust helper or a
    // guessed package from a JNI call site.
    if !matches!(owner, ATOMIC | ATOMIC_INT | ATOMIC_REF)
        || !super::owns(owner)
        || engine.java_methods.classes[owner].state != State::Initializing(engine.current_tid)
        || engine.java_methods.classes[owner].source.is_some()
    {
        return Err(invalid(
            "atomic initialization needs its owning bootstrap frame",
        ));
    }
    let lookup = caller_lookup(engine, owner)?;
    let ty = if owner == ATOMIC_REF {
        "Ljava/lang/Object;"
    } else {
        "I"
    };
    let handle = find_field_handle(engine, lookup, owner, "value", ty)?;
    publish(engine, owner, "VALUE", VAR_DESC, handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances::Construction;
    fn reference(field: &Value) -> u64 {
        let Value::Reference(id) = *field else {
            panic!("expected reference")
        };
        assert_ne!(id, 0);
        id
    }
    #[test]
    fn atomic_reference_binds_object_and_starts_with_null() {
        let mut e = Engine::new().unwrap();
        assert!(initialize_atomic(&mut e, ATOMIC_REF).is_err());
        let first = crate::java::bootstrap::new_default(
            &mut e,
            ATOMIC_REF,
            "Ljava/util/concurrent/atomic/AtomicReference;",
        )
        .unwrap();
        let class = &e.java_methods.classes[ATOMIC_REF];
        assert_eq!(
            class.fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(-1_848_883_965_231_344_442)
        );
        let handle = reference(&class.fields[&("VALUE".into(), VAR_DESC.into())]);
        let binding = &e.java_methods.field_handles[&handle];
        assert_eq!(binding.owner, ATOMIC_REF);
        assert_eq!(binding.name, "value");
        assert_eq!(binding.access_flags, 0x42);
        assert_eq!(binding.descriptor, "Ljava/lang/Object;");
        assert_eq!(binding.coordinate, e.classes[ATOMIC_REF]);
        assert_eq!(binding.var_type, e.classes["java/lang/Object"]);
        assert_eq!(binding.access_modes, 0x0007_ffff);
        let instance = &e.java_instances.values[&first];
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(
            instance.fields[&(
                ATOMIC_REF.into(),
                "value".into(),
                "Ljava/lang/Object;".into()
            )],
            Value::Reference(0)
        );
        let second = crate::java::bootstrap::new_default(
            &mut e,
            ATOMIC_REF,
            "Ljava/util/concurrent/atomic/AtomicReference;",
        )
        .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            reference(
                &e.java_methods.classes[ATOMIC_REF].fields[&("VALUE".into(), VAR_DESC.into())]
            ),
            handle
        );
    }
    #[test]
    fn atomic_initializer_publishes_real_field_and_preserves_handle_identity() {
        let mut e = Engine::new().unwrap();
        assert!(initialize_atomic(&mut e, ATOMIC).is_err());
        classes::initialize_engine(&mut e, ATOMIC, 1).unwrap();
        let class = &e.java_methods.classes[ATOMIC];
        assert_eq!(class.state, State::Initialized);
        assert_eq!(
            class.fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(4_654_671_469_794_556_979)
        );
        let handle = reference(&class.fields[&("VALUE".into(), VAR_DESC.into())]);
        let metadata = &e.java_methods.field_handles[&handle];
        assert_eq!(metadata.owner, ATOMIC);
        assert_eq!(metadata.name, "value");
        assert_eq!(metadata.descriptor, "I");
        assert_eq!(metadata.access_flags, 0x42);
        assert_eq!(metadata.var_type, e.java_methods.primitive_classes[&b'I']);
        assert_eq!(metadata.coordinate, e.classes[ATOMIC]);
        assert_eq!(metadata.access_modes, 0x7fff_ffff);
        let object = &e.java_instances.values[&handle];
        assert_eq!(object.class, HANDLE);
        assert_eq!(object.construction, Construction::Complete);
        assert_eq!(object.constructed_owners.len(), 3);
        assert!(!object
            .fields
            .contains_key(&(HANDLE.into(), "artField".into(), "J".into())));
        let base = "java/lang/invoke/VarHandle";
        for (name, value) in [
            ("varType", metadata.var_type),
            ("coordinateType0", metadata.coordinate),
            ("coordinateType1", 0),
        ] {
            assert_eq!(
                object.fields[&(base.into(), name.into(), CLASS.into())],
                Value::Reference(value)
            );
        }
        assert_eq!(
            object.fields[&(base.into(), "accessModesBitMask".into(), "I".into())],
            Value::Int(i32::MAX)
        );
        assert!(e.java_methods.ids.is_empty() && e.java_methods.field_ids.is_empty());
        let cursor = e.objects.next;
        classes::initialize_engine(&mut e, ATOMIC, 1).unwrap();
        assert_eq!(cursor, e.objects.next);
        let lookup = caller_lookup(&mut e, ATOMIC).unwrap();
        let other = caller_lookup(&mut e, ATOMIC).unwrap();
        assert_ne!(lookup, other);
        let second = find_field_handle(&mut e, lookup, ATOMIC, "value", "I").unwrap();
        assert_ne!(handle, second);
        assert_eq!(
            e.java_methods.field_handles[&second],
            e.java_methods.field_handles[&handle]
        );
        let public = reference(
            &e.java_methods.classes[LOOKUP].fields[&("PUBLIC_LOOKUP".into(), LOOKUP_DESC.into())],
        );
        assert!(find_field_handle(&mut e, public, ATOMIC, "value", "I").is_err());
    }
    #[test]
    fn atomic_integer_binds_its_own_volatile_field_and_constructs_number() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, ATOMIC, 1).unwrap();
        let target = MemberReference {
            owner: format!("L{ATOMIC_INT};"),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        let id = instances::allocate(&mut e, ATOMIC_INT, &target.owner).unwrap();
        assert!(constructors::invoke(&mut e, &target, id).unwrap());
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Number"));
        assert_eq!(
            instance.fields[&(ATOMIC_INT.into(), "value".into(), "I".into())],
            Value::Int(0)
        );
        let value = ("VALUE".into(), VAR_DESC.into());
        let class = &e.java_methods.classes[ATOMIC_INT];
        assert_eq!(
            class.fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(6_214_790_243_416_807_050)
        );
        let handle = reference(&class.fields[&value]);
        assert_ne!(
            handle,
            reference(&e.java_methods.classes[ATOMIC].fields[&value])
        );
        let field = &e.java_methods.field_handles[&handle];
        assert_eq!(field.owner, ATOMIC_INT);
        assert_eq!(field.coordinate, e.classes[ATOMIC_INT]);
        assert_eq!(field.access_flags, 0x42);
        assert_eq!(field.descriptor, "I");
    }

    #[test]
    fn failed_reflective_binding_keeps_initializer_unpublished() {
        let mut e = Engine::new().unwrap();
        let class = e.java_methods.classes.get_mut(ATOMIC).unwrap();
        std::sync::Arc::get_mut(&mut class.definition)
            .unwrap()
            .fields
            .retain(|f| f.name != "value");
        let result = classes::initialize_engine(&mut e, ATOMIC, 1);
        assert!(
            matches!(result,Err(Error::JavaLinkingUnavailable(ref msg)) if msg.contains("NoSuchFieldException"))
        );
        let class = &e.java_methods.classes[ATOMIC];
        assert_eq!(class.state, State::Uninitialized);
        assert_eq!(
            class.fields[&("VALUE".into(), VAR_DESC.into())],
            Value::Reference(0)
        );
        assert!(e.java_methods.field_handles.is_empty());
        assert_eq!(
            e.java_methods.classes["java/lang/invoke/VarHandle"].state,
            State::Uninitialized
        );
    }

    #[test]
    fn lookup_constants_and_immutable_overloads_are_stable() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, LOOKUP, 1).unwrap();
        let fields = &e.java_methods.classes[LOOKUP].fields;
        let mut set = std::collections::HashSet::new();
        for (name, mode) in [("PUBLIC_LOOKUP", 1), ("IMPL_LOOKUP", 15)] {
            let id = reference(&fields[&(name.into(), LOOKUP_DESC.into())]);
            assert!(set.insert(id));
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.class, LOOKUP);
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(
                instance.fields[&(LOOKUP.into(), "lookupClass".into(), CLASS.into())],
                Value::Reference(e.classes["java/lang/Object"])
            );
            assert_eq!(
                instance.fields[&(LOOKUP.into(), "allowedModes".into(), "I".into())],
                Value::Int(mode)
            );
        }
        let wrapper = reference(&fields[&("STRING_TO_STRING_FACTORY".into(), MAP.into())]);
        let view = &e.java_instances.values[&wrapper];
        assert_eq!(view.class, WRAPPER);
        let map = reference(&view.fields[&(WRAPPER.into(), "m".into(), MAP.into())]);
        let entries = &e.java_methods.string_factories[&map];
        assert_eq!(entries.len(), 17);
        let string = e.classes["java/lang/String"];
        let key = string_factories::ConstructorKey {
            declaring: string,
            parameters: vec![e.classes["[B"], e.java_methods.primitive_classes[&b'B']],
        };
        let bound = &entries[&key];
        assert_eq!(bound.factory.descriptor, "([BB)Ljava/lang/String;");
        assert_eq!(bound.declaring, e.classes["java/lang/StringFactory"]);
        assert_eq!(bound.return_type, string);
        for name in [
            "java/lang/StringFactory",
            "java/lang/StringBuilder",
            "java/lang/StringBuffer",
            "java/nio/charset/Charset",
        ] {
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
        assert_eq!(
            e.java_instances.values[&map].fields[&(HASH_MAP.into(), "size".into(), "I".into())],
            Value::Int(17)
        );
        assert_eq!(
            e.java_methods.classes["java/lang/reflect/Constructor"].state,
            State::Initialized
        );
        assert_eq!(
            e.java_methods.classes["java/lang/String"].state,
            State::Uninitialized
        );
        let cursor = e.objects.next;
        classes::initialize_engine(&mut e, LOOKUP, 1).unwrap();
        assert_eq!(e.objects.next, cursor);
    }

    #[test]
    fn failed_constructor_initialization_does_not_publish_factory_map() {
        let mut e = Engine::new().unwrap();
        e.java_methods
            .classes
            .get_mut("java/lang/reflect/Constructor")
            .unwrap()
            .state = State::Initializing(2);
        assert!(matches!(
            classes::initialize_engine(&mut e, LOOKUP, 1),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert_eq!(e.java_methods.classes[LOOKUP].state, State::Uninitialized);
        assert_eq!(
            e.java_methods.classes[LOOKUP].fields[&("STRING_TO_STRING_FACTORY".into(), MAP.into())],
            Value::Reference(0)
        );
        assert!(e.java_methods.string_factories.is_empty());
    }
}
