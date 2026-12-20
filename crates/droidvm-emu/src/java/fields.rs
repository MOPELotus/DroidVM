//! DEX field access. Resolve before checking the opcode and caller.
mod host;
mod search;
use super::values::Value;
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operand {
    Word(u32),
    Wide(u64),
    Reference(u64),
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaField(reason.into())
}
fn resolve(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    kind: u8,
    is_static: bool,
) -> Result<(String, u32), Error> {
    if super::Descriptor::parse(&format!("(){}", target.descriptor))
        .map_err(|_| invalid("invalid field descriptor"))?
        .result
        .is_none()
    {
        return Err(invalid("void is not a field type"));
    }
    let owner = super::classes::name(&target.owner)?;
    super::archive::ensure_loaded(engine, &owner)?;
    let definition = engine.java_methods.classes[&owner].definition.clone();
    if definition.access_flags & 1 == 0 && !super::classes::same_package(caller, &owner) {
        return Err(invalid("inaccessible field owner class"));
    }
    let (owner, index) = search::declaration(engine, &owner, target)?;
    let field = &engine.java_methods.classes[&owner].definition.fields[index];
    if field.is_static != (field.access_flags & 8 != 0) || field.is_static != is_static {
        return Err(invalid("field opcode staticness differs from declaration"));
    }
    if field.access_flags & 0x50 == 0x50 {
        return Err(invalid("field cannot be both final and volatile"));
    }
    let actual_kind = match target.descriptor.as_str() {
        "I" | "F" => 0,
        "J" | "D" => 1,
        "Z" => 3,
        "B" => 4,
        "C" => 5,
        "S" => 6,
        descriptor if descriptor.starts_with(['L', '[']) => 2,
        _ => return Err(invalid("invalid field descriptor")),
    };
    if kind != actual_kind {
        return Err(invalid("static field opcode type differs from descriptor"));
    }
    let flags = field.access_flags;
    if flags & 1 == 0 {
        if flags & 2 != 0 {
            if caller != owner {
                return Err(invalid("private static field access"));
            }
        } else if !super::classes::same_package(caller, &owner)
            && (flags & 4 == 0 || !super::assignability::subtype(engine, caller, &owner)?)
        {
            return Err(invalid("static field is inaccessible to caller"));
        }
    }
    Ok((owner, flags))
}
pub(super) fn encode(
    engine: &mut Engine,
    descriptor: &str,
    value: Operand,
) -> Result<Value, Error> {
    Ok(match (descriptor, value) {
        ("I", Operand::Word(value)) => Value::Int(value as i32),
        ("F", Operand::Word(value)) => Value::FloatBits(value),
        ("J", Operand::Wide(value)) => Value::Long(value as i64),
        ("D", Operand::Wide(value)) => Value::DoubleBits(value),
        ("Z", Operand::Word(value @ 0..=1)) => Value::Boolean(value != 0),
        ("B", Operand::Word(value)) => Value::Byte(value as i8),
        ("C", Operand::Word(value)) => Value::Char(value as u16),
        ("S", Operand::Word(value)) => Value::Short(value as i16),
        (name, Operand::Reference(value)) if name.starts_with(['L', '[']) => {
            if !super::assignability::reference(engine, value, name)? {
                return Err(invalid("reference is not assignable to static field"));
            }
            Value::Reference(value)
        }
        _ => return Err(invalid("unsupported or incompatible static field operand")),
    })
}
pub(super) fn decode(descriptor: &str, value: &Value) -> Result<Operand, Error> {
    let matches = match (descriptor, value) {
        ("I", Value::Int(_))
        | ("F", Value::FloatBits(_))
        | ("J", Value::Long(_))
        | ("D", Value::DoubleBits(_))
        | ("Z", Value::Boolean(_))
        | ("B", Value::Byte(_))
        | ("C", Value::Char(_))
        | ("S", Value::Short(_)) => true,
        (name, Value::Reference(_)) => name.starts_with(['L', '[']),
        _ => false,
    };
    if !matches {
        return Err(invalid("static field storage type differs from descriptor"));
    }
    Ok(decode_value(value))
}
fn decode_value(value: &Value) -> Operand {
    match value {
        Value::Int(value) => Operand::Word(*value as u32),
        Value::FloatBits(value) => Operand::Word(*value),
        Value::Long(value) => Operand::Wide(*value as u64),
        Value::DoubleBits(value) => Operand::Wide(*value),
        Value::Reference(value) => Operand::Reference(*value),
        Value::Boolean(value) => Operand::Word(u32::from(*value)),
        Value::Byte(value) => Operand::Word(i32::from(*value) as u32),
        Value::Char(value) => Operand::Word(u32::from(*value)),
        Value::Short(value) => Operand::Word(i32::from(*value) as u32),
    }
}
// An Engine runs only one guest instruction stream at a time. Each whole
// Value access (including wide fields) is indivisible: there is no yield,
// class initialization or VM callback inside these helpers. The scheduler's
// order is a single synchronization order across both JNI and DEX accesses.
// The fences preserve ordering with surrounding memory operations. They do
// not permit concurrent host access to the backing maps.
pub(super) fn load_slot(slot: &Value, flags: u32) -> Value {
    let value = slot.clone();
    if flags & 0x40 != 0 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
    }
    value
}
pub(super) fn store_slot(slot: &mut Value, flags: u32, value: Value) {
    if flags & 0x40 != 0 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
    }
    *slot = value;
    if flags & 0x40 != 0 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    }
}
pub(super) fn read(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    kind: u8,
) -> Result<Operand, Error> {
    let (owner, flags) = resolve(engine, caller, target, kind, true)?;
    super::classes::initialize_engine(engine, &owner, engine.current_tid)?;
    let value = engine.java_methods.classes[&owner]
        .fields
        .get(&(target.name.clone(), target.descriptor.clone()))
        .ok_or_else(|| invalid("static field storage unavailable"))?;
    decode(&target.descriptor, &load_slot(value, flags))
}
pub(super) fn write(
    engine: &mut Engine,
    caller: &str,
    _method: &str,
    target: &MemberReference,
    kind: u8,
    operand: Operand,
) -> Result<(), Error> {
    let (owner, flags) = resolve(engine, caller, target, kind, true)?;
    // ART CanBeChangedBy applies the same declaring-class rule to static fields.
    if flags & 16 != 0 && caller != owner {
        return Err(invalid("final static field write outside declaring class"));
    }
    let value = encode(engine, &target.descriptor, operand)?;
    super::classes::initialize_engine(engine, &owner, engine.current_tid)?;
    let slot = engine
        .java_methods
        .classes
        .get_mut(&owner)
        .unwrap()
        .fields
        .get_mut(&(target.name.clone(), target.descriptor.clone()))
        .ok_or_else(|| invalid("static field storage unavailable"))?;
    store_slot(slot, flags, value);
    Ok(())
}

fn instance_key(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    kind: u8,
    receiver: u64,
) -> Result<((String, String, String), u32), Error> {
    let (owner, flags) = resolve(engine, caller, target, kind, false)?;
    let instance = engine.java_instances.values.get(&receiver).ok_or_else(|| {
        invalid("null or unknown instance field receiver; Java exception delivery unavailable")
    })?;
    match instance.construction {
        super::instances::Construction::Complete => {}
        super::instances::Construction::Running(tid) if tid == engine.current_tid => {}
        _ => {
            return Err(invalid(
                "uninitialized or foreign-thread constructing field receiver",
            ))
        }
    }
    let actual = instance.class.clone();
    let symbolic = super::classes::name(&target.owner)?;
    if !super::assignability::subtype(engine, &actual, &symbolic)? {
        return Err(invalid(
            "instance field receiver outside referenced hierarchy",
        ));
    }
    // Cross-package protected access additionally narrows the receiver to caller/subtype.
    if flags & 4 != 0
        && !super::classes::same_package(caller, &owner)
        && !super::assignability::subtype(engine, &actual, caller)?
    {
        return Err(invalid(
            "protected instance field receiver is outside caller hierarchy",
        ));
    }
    Ok((
        (owner, target.name.clone(), target.descriptor.clone()),
        flags,
    ))
}
pub(super) fn read_instance(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    kind: u8,
    receiver: u64,
) -> Result<Operand, Error> {
    let (key, flags) = instance_key(engine, caller, target, kind, receiver)?;
    let value = engine.java_instances.values[&receiver]
        .fields
        .get(&key)
        .ok_or_else(|| {
            Error::InvalidJavaField(format!(
                "instance field storage unavailable: {}->{}:{}",
                target.owner, target.name, target.descriptor
            ))
        })?;
    decode(&target.descriptor, &load_slot(value, flags))
}
pub(super) fn write_instance(
    engine: &mut Engine,
    caller: &str,
    _method: &str,
    target: &MemberReference,
    kind: u8,
    receiver: u64,
    operand: Operand,
) -> Result<(), Error> {
    let (key, flags) = instance_key(engine, caller, target, kind, receiver)?;
    // Android ART CanBeChangedBy permits a final field write only from its
    // declaring class; it does not impose the JVM constructor-only rule.
    if flags & 16 != 0 && caller != key.0 {
        return Err(invalid(
            "final instance field write outside declaring class",
        ));
    }
    let value = encode(engine, &target.descriptor, operand)?;
    let slot = engine
        .java_instances
        .values
        .get_mut(&receiver)
        .unwrap()
        .fields
        .get_mut(&key)
        .ok_or_else(|| {
            Error::InvalidJavaField(format!(
                "instance field storage unavailable: {}->{}:{}",
                target.owner, target.name, target.descriptor
            ))
        })?;
    store_slot(slot, flags, value);
    Ok(())
}

#[cfg(test)]
mod inheritance_tests;
#[cfg(test)]
mod tests {
    use super::super::classes::State;
    use super::*;
    use droidvm_apk::dex::{Class, Field, InitialValue};
    pub(super) fn field(name: &str, descriptor: &str, flags: u32, seed: InitialValue) -> Field {
        Field {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: flags,
            is_static: flags & 8 != 0,
            initial_value: if flags & 8 != 0 { Some(seed) } else { None },
            initial_value_explicit: flags & 8 != 0,
        }
    }
    pub(super) fn install(engine: &mut Engine, name: &str, parent: &str, fields: Vec<Field>) {
        let definition = Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields,
            methods: vec![],
        };
        engine.java_methods.classes.insert(
            name.into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
    }
    fn target(name: &str, descriptor: &str) -> MemberReference {
        MemberReference {
            owner: "Lpkg/Holder;".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }
    type ScalarCase = (
        &'static str,
        &'static str,
        u8,
        InitialValue,
        Operand,
        Operand,
    );
    fn scalar_cases() -> [ScalarCase; 8] {
        [
            (
                "i",
                "I",
                0,
                InitialValue::Int(2),
                Operand::Word(u32::MAX),
                Operand::Word(u32::MAX),
            ),
            (
                "f",
                "F",
                0,
                InitialValue::FloatBits(0),
                Operand::Word(0x7fc0_1234),
                Operand::Word(0x7fc0_1234),
            ),
            (
                "j",
                "J",
                1,
                InitialValue::Long(0),
                Operand::Wide(u64::MAX),
                Operand::Wide(u64::MAX),
            ),
            (
                "d",
                "D",
                1,
                InitialValue::DoubleBits(0),
                Operand::Wide(0x7ff8_1234_5678_9abc),
                Operand::Wide(0x7ff8_1234_5678_9abc),
            ),
            (
                "z",
                "Z",
                3,
                InitialValue::Boolean(false),
                Operand::Word(1),
                Operand::Word(1),
            ),
            (
                "b",
                "B",
                4,
                InitialValue::Byte(0),
                Operand::Word(255),
                Operand::Word(u32::MAX),
            ),
            (
                "c",
                "C",
                5,
                InitialValue::Char(0),
                Operand::Word(u32::MAX),
                Operand::Word(65535),
            ),
            (
                "s",
                "S",
                6,
                InitialValue::Short(0),
                Operand::Word(65535),
                Operand::Word(u32::MAX),
            ),
        ]
    }
    #[test]
    fn scalar_field_kinds_preserve_bits_and_narrow_integer_widths() {
        let mut engine = Engine::new().unwrap();
        let cases = scalar_cases();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            cases
                .iter()
                .map(|(name, descriptor, _, seed, _, _)| field(name, descriptor, 9, seed.clone()))
                .collect(),
        );
        assert_eq!(
            read(&mut engine, "Caller", &target("i", "I"), 0).unwrap(),
            Operand::Word(2)
        );
        for (name, descriptor, kind, _, input, output) in cases {
            write(
                &mut engine,
                "Caller",
                "run",
                &target(name, descriptor),
                kind,
                input,
            )
            .unwrap();
            assert_eq!(
                read(&mut engine, "Caller", &target(name, descriptor), kind).unwrap(),
                output
            );
        }
        assert!(write(
            &mut engine,
            "Caller",
            "run",
            &target("z", "Z"),
            3,
            Operand::Word(2)
        )
        .is_err());
        assert_eq!(
            read(&mut engine, "Caller", &target("z", "Z"), 3).unwrap(),
            Operand::Word(1)
        );
    }
    #[test]
    fn object_assignment_checks_real_identity_and_keeps_storage_on_failure() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            vec![
                field("list", "Ljava/util/List;", 9, InitialValue::Null),
                field("text", "Ljava/lang/String;", 9, InitialValue::Null),
            ],
        );
        let list =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/util/ArrayList;")
                .unwrap();
        write(
            &mut engine,
            "Caller",
            "run",
            &target("list", "Ljava/util/List;"),
            2,
            Operand::Reference(list),
        )
        .unwrap();
        let text = engine.new_string("test").unwrap();
        write(
            &mut engine,
            "Caller",
            "run",
            &target("text", "Ljava/lang/String;"),
            2,
            Operand::Reference(text),
        )
        .unwrap();
        let generic =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/lang/Object;").unwrap();
        for object in [generic, 123] {
            assert!(write(
                &mut engine,
                "Caller",
                "run",
                &target("list", "Ljava/util/List;"),
                2,
                Operand::Reference(object)
            )
            .is_err());
        }
        assert_eq!(
            read(
                &mut engine,
                "Caller",
                &target("list", "Ljava/util/List;"),
                2
            )
            .unwrap(),
            Operand::Reference(list)
        );
        write(
            &mut engine,
            "Caller",
            "run",
            &target("list", "Ljava/util/List;"),
            2,
            Operand::Reference(0),
        )
        .unwrap();
    }
    #[test]
    fn access_final_volatile_instance_and_opcode_checks_prevent_invalid_writes() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            vec![
                field("private", "I", 10, InitialValue::Int(0)),
                field("final", "I", 25, InitialValue::Int(0)),
                field("volatile", "I", 89, InitialValue::Int(0)),
                field("instance", "I", 1, InitialValue::Int(0)),
                field("protected", "I", 12, InitialValue::Int(0)),
            ],
        );
        assert!(read(&mut engine, "pkg/Peer", &target("private", "I"), 0).is_err());
        assert!(write(
            &mut engine,
            "pkg/Peer",
            "run",
            &target("final", "I"),
            0,
            Operand::Word(1)
        )
        .is_err());
        assert!(read(&mut engine, "Caller", &target("volatile", "I"), 0).is_err());
        assert!(read(&mut engine, "Caller", &target("instance", "I"), 0).is_err());
        assert!(read(&mut engine, "pkg/Holder", &target("private", "I"), 2).is_err());
        assert_eq!(
            engine.java_methods.classes["pkg/Holder"].state,
            State::Uninitialized
        );
        let class = engine.java_methods.classes.get_mut("pkg/Holder").unwrap();
        class.state = State::Initializing(1);
        class.static_values_applied = true;
        write(
            &mut engine,
            "pkg/Holder",
            "<clinit>",
            &target("final", "I"),
            0,
            Operand::Word(9),
        )
        .unwrap();
        assert_eq!(
            read(&mut engine, "pkg/Holder", &target("final", "I"), 0).unwrap(),
            Operand::Word(9)
        );
        install(&mut engine, "other/Sub", "pkg/Holder", vec![]);
        write(
            &mut engine,
            "other/Sub",
            "run",
            &target("protected", "I"),
            0,
            Operand::Word(1),
        )
        .unwrap();
        assert_eq!(
            engine.java_methods.classes["other/Sub"].state,
            State::Uninitialized
        );
    }
    #[test]
    fn other_thread_initialization_wait_and_corrupt_storage_do_not_return_fake_values() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            vec![field("value", "I", 9, InitialValue::Int(3))],
        );
        engine
            .java_methods
            .classes
            .get_mut("pkg/Holder")
            .unwrap()
            .state = State::Initializing(2);
        assert!(matches!(
            read(&mut engine, "Caller", &target("value", "I"), 0),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert_eq!(
            engine.java_methods.classes["pkg/Holder"].fields[&("value".into(), "I".into())],
            Value::Int(0)
        );
        let class = engine.java_methods.classes.get_mut("pkg/Holder").unwrap();
        class.state = State::Initialized;
        class
            .fields
            .insert(("value".into(), "I".into()), Value::Reference(0));
        assert!(read(&mut engine, "Caller", &target("value", "I"), 0).is_err());
        assert!(read(&mut engine, "Caller", &target("absent", "I"), 0).is_err());
    }
    fn instance(engine: &mut Engine, descriptor: &str, flags: u32) -> u64 {
        install(
            engine,
            "pkg/Holder",
            "java/lang/Object",
            vec![field("value", descriptor, flags, InitialValue::Int(0))],
        );
        let object =
            super::super::instances::allocate(engine, "pkg/Holder", "Lpkg/Holder;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        object
    }
    #[test]
    fn instance_scalar_fields_preserve_bits_without_reinitializing_the_declaring_class() {
        for (_, descriptor, kind, _, operand, expected) in scalar_cases() {
            let mut engine = Engine::new().unwrap();
            let object = instance(&mut engine, descriptor, 1);
            engine
                .java_methods
                .classes
                .get_mut("pkg/Holder")
                .unwrap()
                .state = State::Uninitialized;
            let target = target("value", descriptor);
            write_instance(
                &mut engine,
                "pkg/Holder",
                "work",
                &target,
                kind,
                object,
                operand,
            )
            .unwrap();
            assert_eq!(
                read_instance(&mut engine, "pkg/Holder", &target, kind, object).unwrap(),
                expected
            );
            assert_eq!(
                engine.java_methods.classes["pkg/Holder"].state,
                State::Uninitialized
            );
        }
    }
    #[test]
    fn instance_reference_fields_preserve_identity_and_reject_incompatible_or_corrupt_values() {
        let mut engine = Engine::new().unwrap();
        let object = instance(&mut engine, "Ljava/lang/Class;", 1);
        let mirror = super::super::types::resolve(&mut engine, "pkg/Holder", "I").unwrap();
        let target = target("value", "Ljava/lang/Class;");
        write_instance(
            &mut engine,
            "pkg/Holder",
            "work",
            &target,
            2,
            object,
            Operand::Reference(mirror),
        )
        .unwrap();
        let string = engine.new_string("wrong type").unwrap();
        for operand in [
            Operand::Reference(string),
            Operand::Reference(17),
            Operand::Word(0),
        ] {
            assert!(write_instance(
                &mut engine,
                "pkg/Holder",
                "work",
                &target,
                2,
                object,
                operand
            )
            .is_err());
            assert_eq!(
                read_instance(&mut engine, "pkg/Holder", &target, 2, object).unwrap(),
                Operand::Reference(mirror)
            );
        }
        write_instance(
            &mut engine,
            "pkg/Holder",
            "work",
            &target,
            2,
            object,
            Operand::Reference(0),
        )
        .unwrap();
        let key = (
            "pkg/Holder".into(),
            "value".into(),
            "Ljava/lang/Class;".into(),
        );
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .fields
            .insert(key, Value::Int(9));
        assert!(read_instance(&mut engine, "pkg/Holder", &target, 2, object).is_err());
    }

    #[test]
    fn instance_access_and_final_rules_follow_android_declaring_class_identity() {
        use super::super::instances::Construction;
        let mut engine = Engine::new().unwrap();
        let object = instance(&mut engine, "I", 0x11);
        let target = target("value", "I");
        for receiver in [0, 19, engine.new_string("not instance").unwrap()] {
            assert!(read_instance(&mut engine, "pkg/Holder", &target, 0, receiver).is_err());
        }
        assert!(write_instance(
            &mut engine,
            "pkg/Peer",
            "work",
            &target,
            0,
            object,
            Operand::Word(5)
        )
        .is_err());
        // ART allows a declaring-class method to change its final instance field.
        write_instance(
            &mut engine,
            "pkg/Holder",
            "work",
            &target,
            0,
            object,
            Operand::Word(7),
        )
        .unwrap();
        assert_eq!(
            read_instance(&mut engine, "pkg/Holder", &target, 0, object).unwrap(),
            Operand::Word(7)
        );
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Allocated;
        assert!(read_instance(&mut engine, "pkg/Holder", &target, 0, object).is_err());
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Running(engine.current_tid);
        write_instance(
            &mut engine,
            "pkg/Holder",
            "<init>",
            &target,
            0,
            object,
            Operand::Word(9),
        )
        .unwrap();
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Running(engine.current_tid + 1);
        assert!(read_instance(&mut engine, "pkg/Holder", &target, 0, object).is_err());
        assert!(write_instance(
            &mut engine,
            "pkg/Holder",
            "work",
            &target,
            0,
            object,
            Operand::Word(10)
        )
        .is_err());
    }
    #[test]
    fn protected_instance_receiver_must_be_a_subtype_of_the_cross_package_caller() {
        let mut engine = Engine::new().unwrap();
        let base = instance(&mut engine, "I", 4);
        install(&mut engine, "other/Child", "pkg/Holder", vec![]);
        let child =
            super::super::instances::allocate(&mut engine, "other/Child", "Lother/Child;").unwrap();
        engine
            .java_instances
            .values
            .get_mut(&child)
            .unwrap()
            .construction = super::super::instances::Construction::Complete;
        let target = target("value", "I");
        assert!(read_instance(&mut engine, "other/Child", &target, 0, base).is_err());
        write_instance(
            &mut engine,
            "other/Child",
            "work",
            &target,
            0,
            child,
            Operand::Word(12),
        )
        .unwrap();
        assert_eq!(
            read_instance(&mut engine, "other/Child", &target, 0, child).unwrap(),
            Operand::Word(12)
        );
        assert_eq!(
            read_instance(&mut engine, "pkg/Peer", &target, 0, base).unwrap(),
            Operand::Word(0)
        );
        // Both symbolic references address the same field on the child.
        let inherited = MemberReference {
            owner: "Lother/Child;".into(),
            name: target.name.clone(),
            descriptor: target.descriptor.clone(),
        };
        assert_eq!(
            read_instance(&mut engine, "other/Child", &inherited, 0, child).unwrap(),
            Operand::Word(12)
        );
        assert!(read_instance(&mut engine, "pkg/Peer", &inherited, 0, base).is_err());
    }
    #[test]
    fn instance_final_volatile_static_mismatch_and_wrong_kinds_never_modify_storage() {
        for flags in [0x51, 9] {
            let mut engine = Engine::new().unwrap();
            let object = instance(&mut engine, "I", flags);
            let target = target("value", "I");
            assert!(read_instance(&mut engine, "pkg/Holder", &target, 0, object).is_err());
            assert!(write_instance(
                &mut engine,
                "pkg/Holder",
                "work",
                &target,
                0,
                object,
                Operand::Word(8)
            )
            .is_err());
        }
        let mut engine = Engine::new().unwrap();
        let object = instance(&mut engine, "I", 1);
        assert!(write_instance(
            &mut engine,
            "pkg/Holder",
            "work",
            &target("value", "I"),
            2,
            object,
            Operand::Reference(0)
        )
        .is_err());
        assert_eq!(
            read_instance(&mut engine, "pkg/Holder", &target("value", "I"), 0, object).unwrap(),
            Operand::Word(0)
        );
    }
    #[test]
    fn volatile_wide_publication_orders_prior_instance_writes_between_guest_threads() {
        let mut e = Engine::new().unwrap();
        let id = instance(&mut e, "I", 1);
        install(
            &mut e,
            "pkg/Signal",
            "java/lang/Object",
            vec![field("epoch", "J", 0x49, InitialValue::Long(0))],
        );
        let epoch = MemberReference {
            owner: "Lpkg/Signal;".into(),
            name: "epoch".into(),
            descriptor: "J".into(),
        };
        let data = target("value", "I");
        let bits = 0xabc1_2345_6789_0123;
        for tid in 1..=2 {
            e.current_tid = tid;
            write_instance(
                &mut e,
                "pkg/Holder",
                "run",
                &data,
                0,
                id,
                Operand::Word(tid),
            )
            .unwrap();
            write(
                &mut e,
                "pkg/Holder",
                "run",
                &epoch,
                1,
                Operand::Wide(bits + u64::from(tid)),
            )
            .unwrap();
            e.current_tid = 3 - tid;
            assert_eq!(
                read(&mut e, "pkg/Holder", &epoch, 1).unwrap(),
                Operand::Wide(bits + u64::from(tid))
            );
            assert_eq!(
                read_instance(&mut e, "pkg/Holder", &data, 0, id).unwrap(),
                Operand::Word(tid)
            );
        }
    }
    #[test]
    fn volatile_instance_references_use_the_same_typed_identity_across_switches() {
        let mut e = Engine::new().unwrap();
        let ty = "Ljava/lang/String;";
        let id = instance(&mut e, ty, 0x41);
        let field = target("value", ty);
        let text = e.new_string("published").unwrap();
        write_instance(
            &mut e,
            "pkg/Holder",
            "run",
            &field,
            2,
            id,
            Operand::Reference(text),
        )
        .unwrap();
        e.current_tid = 2;
        assert_eq!(
            read_instance(&mut e, "pkg/Holder", &field, 2, id).unwrap(),
            Operand::Reference(text)
        );
        assert!(write_instance(
            &mut e,
            "pkg/Holder",
            "run",
            &field,
            2,
            id,
            Operand::Reference(id)
        )
        .is_err());
        assert_eq!(
            read_instance(&mut e, "pkg/Holder", &field, 2, id).unwrap(),
            Operand::Reference(text)
        );
    }
    #[test]
    fn android_static_final_write_allows_declaring_class_methods_and_initializes_storage() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            vec![field("value", "I", 25, InitialValue::Int(3))],
        );
        let target = target("value", "I");
        write(
            &mut engine,
            "pkg/Holder",
            "ordinaryMethod",
            &target,
            0,
            Operand::Word(7),
        )
        .unwrap();
        assert_eq!(
            engine.java_methods.classes["pkg/Holder"].state,
            State::Initialized
        );
        assert_eq!(
            read(&mut engine, "Caller", &target, 0).unwrap(),
            Operand::Word(7)
        );
        for caller in ["pkg/Peer", "other/Caller"] {
            assert!(write(
                &mut engine,
                caller,
                "<clinit>",
                &target,
                0,
                Operand::Word(9)
            )
            .is_err());
        }
        assert_eq!(
            read(&mut engine, "Caller", &target, 0).unwrap(),
            Operand::Word(7)
        );
    }
}
