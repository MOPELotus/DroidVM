//! Android 16 libcore serialPersistentFields arrays and exception initialization.
use crate::java::{
    arrays,
    classes::{self, State},
    constructors, fields, instances, types,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const NOT_FOUND: &str = "java/lang/ClassNotFoundException";
const INITIALIZER: &str = "java/lang/ExceptionInInitializerError";
const FIELD: &str = "java/io/ObjectStreamField";
const ARRAY: &str = "[Ljava/io/ObjectStreamField;";

/// Construct the array in declaration order. Only the caller publishes it.
pub(super) fn serial_fields(
    e: &mut Engine,
    owner: &str,
    entries: &[(&str, &str)],
) -> Result<u64, Error> {
    let len = i32::try_from(entries.len())
        .map_err(|_| Error::InvalidJavaArray("too many serialization fields".into()))?;
    let array = arrays::allocate(e, owner, ARRAY, len)?;
    for (index, &(name, descriptor)) in (0..len).zip(entries) {
        let field = instances::allocate(e, owner, "Ljava/io/ObjectStreamField;")?;
        let literal = e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())?;
        // Reading a wrapper TYPE is an active static use. A class literal
        // only resolves its type.
        let wrapper = match descriptor {
            "I" => Some("Integer"),
            "J" => Some("Long"),
            "D" => Some("Double"),
            "Z" => Some("Boolean"),
            _ => None,
        };
        let ty = if let Some(wrapper) = wrapper {
            let target = MemberReference {
                owner: format!("Ljava/lang/{wrapper};"),
                name: "TYPE".into(),
                descriptor: "Ljava/lang/Class;".into(),
            };
            let fields::Operand::Reference(mirror) = fields::read(e, owner, &target, 2)? else {
                return Err(Error::InvalidJavaField(format!(
                    "{wrapper}.TYPE must be a Class"
                )));
            };
            mirror
        } else {
            types::resolve(e, owner, descriptor)?
        };
        // ObjectStreamField.java:70–72,91–105. Names are non-null literals.
        // Objects.requireNonNull(type) runs before storing the type. The
        // The typeSignature cache stays unset until getSignature() (351–364).
        classes::initialize_engine(e, "java/util/Objects", e.current_tid)?;
        if ty == 0 {
            return Err(Error::UncaughtJavaException {
                object: constructors::throwable::throw_null(e)?,
            });
        }
        constructors::bootstrap(
            e,
            field,
            FIELD,
            &[
                ("name", "Ljava/lang/String;", Value::Reference(literal)),
                ("type", "Ljava/lang/Class;", Value::Reference(ty)),
                ("unshared", "Z", Value::Boolean(false)),
                ("field", "Ljava/lang/reflect/Field;", Value::Reference(0)),
                ("signature", "Ljava/lang/String;", Value::Reference(0)),
            ],
        )?;
        arrays::put_reference(e, array, index, field)?;
    }
    Ok(array)
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    let field_name = match name {
        NOT_FOUND => "ex",
        INITIALIZER => "exception",
        _ => return Err(Error::JavaClassInitializationUnavailable(name.into())),
    };
    let class = &e.java_methods.classes[name];
    if class.source.is_some()
        || class.state != State::Initializing(e.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    let array = serial_fields(e, name, &[(field_name, "Ljava/lang/Throwable;")])?;
    fields::write(
        e,
        name,
        "<clinit>",
        &MemberReference {
            owner: format!("L{name};"),
            name: "serialPersistentFields".into(),
            descriptor: ARRAY.into(),
        },
        2,
        fields::Operand::Reference(array),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances::Construction;

    #[test]
    fn empty_array_resolves_the_component_without_initializing_it() {
        let mut e = Engine::new().unwrap();
        let array = serial_fields(&mut e, NOT_FOUND, &[]).unwrap();
        assert_eq!(arrays::descriptor(&e, array), Some(ARRAY));
        assert_eq!(arrays::length(&e, array).unwrap(), 0);
        for name in [FIELD, "java/util/Objects", "java/lang/Integer"] {
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
    }

    #[test]
    fn class_literals_and_integer_type_preserve_order_and_mirror_identity() {
        let mut e = Engine::new().unwrap();
        let files = "[Ljava/io/File;";
        let entries = [("files", files), ("count", "I"), ("limit", "I")];
        let array = serial_fields(&mut e, NOT_FOUND, &entries).unwrap();
        assert_eq!(arrays::length(&e, array).unwrap(), 3);
        for name in [FIELD, "java/util/Objects", "java/lang/Integer"] {
            assert_eq!(e.java_methods.classes[name].state, State::Initialized);
        }
        for name in [
            "java/io/File",
            "java/lang/Integer$IntegerCache",
            "java/lang/Comparable",
        ] {
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
        let int = e.java_methods.primitive_classes[&b'I'];
        let mirrors = [e.classes[files], int, int];
        for (index, ((name, _), mirror)) in entries.into_iter().zip(mirrors).enumerate() {
            let id = arrays::get_reference(&e, array, index as i32).unwrap();
            let literal = e
                .intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            check_instance(&e, id, literal, mirror);
        }
    }

    #[test]
    fn recursive_integer_initialization_cannot_substitute_a_primitive_for_a_null_type() {
        let mut e = Engine::new().unwrap();
        // A same-thread recursive read observes the current static value.
        e.java_methods
            .classes
            .get_mut("java/lang/Integer")
            .unwrap()
            .state = State::Initializing(e.current_tid);
        let err = serial_fields(&mut e, NOT_FOUND, &[("count", "I")]).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("expected Objects.requireNonNull to throw, got {err:?}");
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        assert_eq!(
            e.java_methods.classes["java/util/Objects"].state,
            State::Initialized
        );
    }

    #[test]
    fn serial_field_is_constructed_once_with_a_throwable_mirror() {
        for (owner, field_name, uid) in [
            (NOT_FOUND, "ex", 9_176_873_029_745_254_542_i64),
            (INITIALIZER, "exception", 1_521_711_792_217_232_256),
        ] {
            check_field(owner, field_name, uid);
        }
    }

    fn check_instance(e: &Engine, id: u64, literal: u64, mirror: u64) {
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, FIELD);
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains(FIELD));
        for (name, ty, expected) in [
            ("name", "Ljava/lang/String;", Value::Reference(literal)),
            ("type", "Ljava/lang/Class;", Value::Reference(mirror)),
            ("field", "Ljava/lang/reflect/Field;", Value::Reference(0)),
            ("signature", "Ljava/lang/String;", Value::Reference(0)),
            ("typeSignature", "Ljava/lang/String;", Value::Reference(0)),
            ("offset", "I", Value::Int(0)),
            ("unshared", "Z", Value::Boolean(false)),
        ] {
            assert_eq!(
                instance.fields[&(FIELD.into(), name.into(), ty.into())],
                expected
            );
        }
    }

    fn check_field(owner: &str, field_name: &str, uid: i64) {
        let mut e = Engine::new().unwrap();
        assert!(initialize(&mut e, owner).is_err());
        classes::initialize_engine(&mut e, owner, 1).unwrap();
        let key = ("serialPersistentFields".into(), ARRAY.into());
        let Value::Reference(array) = e.java_methods.classes[owner].fields[&key] else {
            panic!()
        };
        assert_eq!(arrays::descriptor(&e, array), Some(ARRAY));
        assert_eq!(arrays::length(&e, array).unwrap(), 1);
        let id = arrays::get_reference(&e, array, 0).unwrap();
        let literal = e
            .intern_utf16_string(&field_name.encode_utf16().collect::<Vec<_>>())
            .unwrap();
        check_instance(&e, id, literal, e.classes["java/lang/Throwable"]);
        let mut constants = vec![(owner, uid)];
        if owner == NOT_FOUND {
            constants.extend([
                ("java/lang/Exception", -3_387_516_993_124_229_948_i64),
                ("java/lang/ReflectiveOperationException", 123_456_789),
            ]);
        }
        for (owner, uid) in constants {
            let class = &e.java_methods.classes[owner];
            assert_eq!(class.state, State::Initialized);
            assert_eq!(
                class.fields[&("serialVersionUID".into(), "J".into())],
                Value::Long(uid)
            );
        }
        classes::initialize_engine(&mut e, owner, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[owner].fields[&key],
            Value::Reference(array)
        );
        assert_eq!(arrays::get_reference(&e, array, 0).unwrap(), id);
    }
}
