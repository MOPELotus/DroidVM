//! Android 16 libcore String.java. Constant fields (including the interned
//! empty string) are applied by the normal class initialization pass.
use crate::java::{classes::State, constructors, fields, instances};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/lang/String";
const COMPARATOR: &str = "java/lang/String$CaseInsensitiveComparator";
const SERIAL_FIELDS: &str = "[Ljava/io/ObjectStreamField;";

pub(super) fn initialize(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let class = &engine.java_methods.classes[OWNER];
    if name != OWNER
        || class.source.is_some()
        || class.state != State::Initializing(engine.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    super::shapes::set_array(engine, OWNER, "serialPersistentFields", SERIAL_FIELDS, 0)?;
    let comparator = instances::allocate(engine, OWNER, &format!("L{COMPARATOR};"))?;
    constructors::bootstrap(engine, comparator, COMPARATOR, &[])?;
    fields::write(
        engine,
        OWNER,
        "<clinit>",
        &MemberReference {
            owner: format!("L{OWNER};"),
            name: "CASE_INSENSITIVE_ORDER".into(),
            descriptor: "Ljava/util/Comparator;".into(),
        },
        2,
        fields::Operand::Reference(comparator),
    )
}

pub(super) fn initialize_utf16(engine: &mut Engine, name: &str) -> Result<(), Error> {
    // Android 16 Class.desiredAssertionStatus always returns false.
    engine.intern_class(name)?;
    fields::write(
        engine,
        name,
        "<clinit>",
        &MemberReference {
            owner: format!("L{name};"),
            name: "$assertionsDisabled".into(),
            descriptor: "Z".into(),
        },
        3,
        fields::Operand::Word(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, classes, instances::Construction, values::Value};

    fn field(e: &Engine, name: &str, ty: &str) -> Value {
        e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())].clone()
    }

    #[test]
    fn constants_use_android_widths_and_share_the_empty_literal() {
        let mut e = Engine::new().unwrap();
        let empty = e.intern_utf16_string(&[]).unwrap();
        assert!(initialize(&mut e, OWNER).is_err());
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(
            field(&e, "EMPTY", "Ljava/lang/String;"),
            Value::Reference(empty)
        );
        assert_eq!(
            field(&e, "serialVersionUID", "J"),
            Value::Long(-6_849_794_470_754_667_710)
        );
        assert_eq!(field(&e, "COMPACT_STRINGS", "Z"), Value::Boolean(true));
        assert_eq!(field(&e, "CODER_LATIN1", "B"), Value::Byte(0));
        assert_eq!(field(&e, "CODER_UTF16", "B"), Value::Byte(1));
        let definition = &e.java_methods.classes[OWNER].definition;
        let instance_fields: Vec<_> = definition
            .fields
            .iter()
            .filter(|f| !f.is_static)
            .map(|f| (f.name.as_str(), f.descriptor.as_str(), f.access_flags))
            .collect();
        assert_eq!(instance_fields, [("count", "I", 18), ("hash", "I", 2)]);
        let id = instances::allocate(&mut e, OWNER, "Ljava/lang/String;").unwrap();
        assert!(e.strings.pending_construction.contains(&id));
        assert!(crate::strings::is_string(&e, id));
    }

    #[test]
    fn comparator_and_serial_fields_are_distinct_and_initialized_once() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let Value::Reference(array) = field(&e, "serialPersistentFields", SERIAL_FIELDS) else {
            panic!()
        };
        assert_eq!(arrays::descriptor(&e, array), Some(SERIAL_FIELDS));
        assert_eq!(arrays::length(&e, array).unwrap(), 0);
        let Value::Reference(comparator) =
            field(&e, "CASE_INSENSITIVE_ORDER", "Ljava/util/Comparator;")
        else {
            panic!()
        };
        let instance = &e.java_instances.values[&comparator];
        assert_eq!(instance.class, COMPARATOR);
        assert_eq!(instance.construction, Construction::Complete);
        for owner in ["java/lang/Object", COMPARATOR] {
            assert!(instance.constructed_owners.contains(owner));
        }
        for name in [
            OWNER,
            COMPARATOR,
            "java/lang/CharSequence",
            "java/util/Comparator",
        ] {
            assert_eq!(
                e.java_methods.classes[name].state,
                State::Initialized,
                "{name}"
            );
        }
        for name in [
            "java/io/ObjectStreamField",
            "java/lang/Comparable",
            "java/io/Serializable",
            "java/lang/constant/Constable",
            "java/lang/constant/ConstantDesc",
        ] {
            assert_eq!(
                e.java_methods.classes[name].state,
                State::Uninitialized,
                "{name}"
            );
        }
        assert_eq!(
            e.java_methods.classes[COMPARATOR].fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(8_575_799_808_933_029_326)
        );
        let next = e.objects.next;
        let fields = e.java_methods.classes[OWNER].fields.clone();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(e.objects.next, next);
        assert_eq!(e.java_methods.classes[OWNER].fields, fields);
    }

    #[test]
    fn comparator_failure_leaves_only_earlier_assignments_visible() {
        let mut e = Engine::new().unwrap();
        e.java_methods.classes.get_mut(COMPARATOR).unwrap().state = State::Initializing(2);
        assert!(matches!(
            classes::initialize_engine(&mut e, OWNER, 1),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        assert!(
            matches!(field(&e,"serialPersistentFields",SERIAL_FIELDS),Value::Reference(id) if id!=0)
        );
        assert_eq!(
            field(&e, "CASE_INSENSITIVE_ORDER", "Ljava/util/Comparator;"),
            Value::Reference(0)
        );
        assert_eq!(e.java_methods.initialization_depth, 0);
    }
}

#[test]
fn utf16_uses_arm64_byte_order_and_does_not_initialize_latin1() {
    use crate::java::{classes, values::Value};
    let mut e = Engine::new().unwrap();
    let owner = "java/lang/StringUTF16";
    let flag = ("$assertionsDisabled".into(), "Z".into());
    assert_eq!(
        e.java_methods.classes[owner].fields[&flag],
        Value::Boolean(false)
    );
    classes::initialize_engine(&mut e, owner, 1).unwrap();
    let fields = &e.java_methods.classes[owner].fields;
    assert_eq!(fields[&flag], Value::Boolean(true));
    for (name, value) in [
        ("HI_BYTE_SHIFT", 0),
        ("LO_BYTE_SHIFT", 8),
        ("MAX_LENGTH", i32::MAX / 2),
    ] {
        assert_eq!(fields[&(name.into(), "I".into())], Value::Int(value));
    }
    assert_eq!(
        e.java_methods.classes["java/lang/StringLatin1"].state,
        State::Uninitialized
    );
}
