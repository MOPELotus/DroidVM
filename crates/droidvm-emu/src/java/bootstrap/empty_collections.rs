//! Source-ordered singleton creation in Android 16 `java.util.Collections`.
//! Algorithm thresholds are materialized by the normal constant-value pass.
//! The Random reference stays null until shuffle needs a generator.
use crate::java::{
    classes::State,
    constructors,
    fields::{self, Operand},
    instances,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/util/Collections";
const SINGLETONS: [(&str, &str, &str); 3] = [
    (
        "EMPTY_SET",
        "Ljava/util/Set;",
        "java/util/Collections$EmptySet",
    ),
    (
        "EMPTY_LIST",
        "Ljava/util/List;",
        "java/util/Collections$EmptyList",
    ),
    (
        "EMPTY_MAP",
        "Ljava/util/Map;",
        "java/util/Collections$EmptyMap",
    ),
];

pub(super) fn initialize(engine: &mut Engine) -> Result<(), Error> {
    let class = engine
        .java_methods
        .classes
        .get(OWNER)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(OWNER.into()))?;
    if !super::owns(OWNER)
        || class.source.is_some()
        || class.definition.name != "Ljava/util/Collections;"
        || class.state != State::Initializing(engine.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    // Each putstatic follows its own constructor. A failed dependency must
    // prevent the corresponding and subsequent references from being published.
    for (name, descriptor, implementation) in SINGLETONS {
        let object = instances::allocate(engine, OWNER, &format!("L{implementation};"))?;
        constructors::bootstrap(engine, object, implementation, &[])?;
        fields::write(
            engine,
            OWNER,
            "<clinit>",
            &MemberReference {
                owner: "Ljava/util/Collections;".into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
            2,
            Operand::Reference(object),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction, values::Value};

    fn reference(engine: &Engine, field: &str, descriptor: &str) -> u64 {
        let value = &engine.java_methods.classes[OWNER].fields[&(field.into(), descriptor.into())];
        let Value::Reference(object) = value else {
            panic!("wrong static field type")
        };
        *object
    }

    #[test]
    fn initialization_materializes_the_thresholds_without_constructing_random() {
        let mut e = Engine::new().unwrap();
        assert!(initialize(&mut e).is_err());
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let class = &e.java_methods.classes[OWNER];
        assert_eq!(class.state, State::Initialized);
        assert_eq!(class.fields.len(), 12);
        for (prefix, expected) in [
            ("BINARYSEARCH", 5000),
            ("REVERSE", 18),
            ("SHUFFLE", 5),
            ("FILL", 25),
            ("ROTATE", 100),
            ("COPY", 10),
            ("REPLACEALL", 11),
            ("INDEXOFSUBLIST", 35),
        ] {
            assert_eq!(
                class.fields[&(format!("{prefix}_THRESHOLD"), "I".into())],
                Value::Int(expected)
            );
        }
        assert_eq!(reference(&e, "r", "Ljava/util/Random;"), 0);
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|instance| instance.class == "java/util/Random"));
    }

    #[test]
    fn singleton_identity_construction_chain_and_default_interfaces_survive_reentry() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let uids = [
            1_582_296_315_990_362_920,
            8_842_843_931_221_139_166,
            6_428_348_081_105_594_320,
        ];
        let objects = SINGLETONS.map(|(name, desc, _)| reference(&e, name, desc));
        assert!(objects[0] != objects[1] && objects[0] != objects[2] && objects[1] != objects[2]);
        for (i, (_, descriptor, implementation)) in SINGLETONS.iter().copied().enumerate() {
            let object = objects[i];
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, implementation);
            assert_eq!(instance.construction, Construction::Complete);
            let class = &e.java_methods.classes[implementation];
            assert_eq!(class.state, State::Initialized);
            assert_eq!(
                class.fields[&("serialVersionUID".into(), "J".into())],
                Value::Long(uids[i])
            );
            let interface = classes::name(descriptor).unwrap();
            assert_eq!(e.java_methods.classes[&interface].state, State::Initialized);
            for owner in [
                implementation,
                "java/lang/Object",
                [
                    "java/util/AbstractSet",
                    "java/util/AbstractList",
                    "java/util/AbstractMap",
                ][i],
            ] {
                assert!(instance.constructed_owners.contains(owner), "{owner}");
            }
            if i < 2 {
                assert!(instance
                    .constructed_owners
                    .contains("java/util/AbstractCollection"));
            }
        }
        let list = &e.java_instances.values[&objects[1]];
        assert_eq!(
            list.fields[&(
                "java/util/AbstractList".into(),
                "modCount".into(),
                "I".into()
            )],
            Value::Int(0)
        );
        let map = &e.java_instances.values[&objects[2]];
        for (name, ty) in [
            ("keySet", "Ljava/util/Set;"),
            ("values", "Ljava/util/Collection;"),
        ] {
            assert_eq!(
                map.fields[&("java/util/AbstractMap".into(), name.into(), ty.into())],
                Value::Reference(0)
            );
        }
        assert_eq!(
            e.java_methods.classes["java/io/Serializable"].state,
            State::Uninitialized
        );
        let count = e.java_instances.values.len();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(
            objects,
            SINGLETONS.map(|(name, desc, _)| reference(&e, name, desc))
        );
        assert_eq!(e.java_instances.values.len(), count);
    }

    #[test]
    fn missing_second_implementation_blocks_list_and_map_publication() {
        let mut e = Engine::new().unwrap();
        assert!(e
            .java_methods
            .classes
            .remove("java/util/Collections$EmptyList")
            .is_some());
        assert!(matches!(
            classes::initialize_engine(&mut e, OWNER, 1),
            Err(Error::JavaClassInitializationUnavailable(class)) if class == "java/util/Collections$EmptyList"
        ));
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        let set = reference(&e, "EMPTY_SET", "Ljava/util/Set;");
        assert_eq!(
            e.java_instances.values[&set].construction,
            Construction::Complete
        );
        assert_eq!(reference(&e, "EMPTY_LIST", "Ljava/util/List;"), 0);
        assert_eq!(reference(&e, "EMPTY_MAP", "Ljava/util/Map;"), 0);
        assert_eq!(
            e.java_methods.classes["java/util/Collections$EmptyMap"].state,
            State::Uninitialized
        );
    }
}
