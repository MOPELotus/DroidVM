//! Android 16 ConcurrentHashMap.java:597–613, 6366–6392.
use super::{art_offsets, class_not_found, runtime, unsafe_singleton};
use crate::java::{
    classes::State,
    fields::{self, Operand},
    types,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const MAP: &str = "java/util/concurrent/ConcurrentHashMap";
const CELL: &str = "java/util/concurrent/ConcurrentHashMap$CounterCell";

fn put(e: &mut Engine, name: &str, descriptor: &str, value: Operand) -> Result<(), Error> {
    let kind = match value {
        Operand::Word(_) => 0,
        Operand::Wide(_) => 1,
        Operand::Reference(_) => 2,
    };
    fields::write(
        e,
        MAP,
        "<clinit>",
        &MemberReference {
            owner: format!("L{MAP};"),
            name: name.into(),
            descriptor: descriptor.into(),
        },
        kind,
        value,
    )
}

// ART Class.getDeclaredFields resolves the types of all declared fields.
// Looking up a field does not initialize its type.
fn resolve_fields(e: &mut Engine, owner: &str) -> Result<(), Error> {
    types::resolve(e, MAP, &format!("L{owner};"))?;
    let definition = e.java_methods.classes[owner].definition.clone();
    for f in &definition.fields {
        types::resolve(e, owner, &f.descriptor)?;
    }
    Ok(())
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let class = &e.java_methods.classes[MAP];
    if class.source.is_some()
        || class.state != State::Initializing(e.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(MAP.into()));
    }
    let n = runtime::available_processors(e, MAP)?;
    put(e, "NCPU", "I", Operand::Word(n))?;
    let array = class_not_found::serial_fields(
        e,
        MAP,
        &[
            (
                "segments",
                "[Ljava/util/concurrent/ConcurrentHashMap$Segment;",
            ),
            ("segmentMask", "I"),
            ("segmentShift", "I"),
        ],
    )?;
    put(
        e,
        "serialPersistentFields",
        "[Ljava/io/ObjectStreamField;",
        Operand::Reference(array),
    )?;
    let u = unsafe_singleton::get(e, MAP)?;
    put(e, "U", "Ljdk/internal/misc/Unsafe;", Operand::Reference(u))?;
    resolve_fields(e, MAP)?;
    for (dest, field, ty) in [
        ("SIZECTL", "sizeCtl", "I"),
        ("TRANSFERINDEX", "transferIndex", "I"),
        ("BASECOUNT", "baseCount", "J"),
        ("CELLSBUSY", "cellsBusy", "I"),
    ] {
        let offset = art_offsets::offset(e, MAP, field, ty)?;
        put(e, dest, "J", Operand::Wide(offset))?;
    }
    resolve_fields(e, CELL)?;
    let offset = art_offsets::offset(e, CELL, "value", "J")?;
    put(e, "CELLVALUE", "J", Operand::Wide(offset))?;
    let (base, scale) =
        unsafe_singleton::layout(e, MAP, "[Ljava/util/concurrent/ConcurrentHashMap$Node;")?;
    put(e, "ABASE", "I", Operand::Word(base))?;
    if !scale.is_power_of_two() {
        return Err(Error::InvalidJavaType("invalid Node[] index scale".into()));
    }
    put(e, "ASHIFT", "I", Operand::Word(scale.trailing_zeros()))?;
    for descriptor in [
        "Ljava/util/concurrent/locks/LockSupport;",
        "Ljava/util/concurrent/ConcurrentHashMap$ReservationNode;",
    ] {
        types::resolve(e, MAP, descriptor)?;
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::java) mod tests {
    use super::*;
    use crate::java::{arrays, classes, constructors, instances, values::Value};
    pub(in crate::java) fn fixture() -> Engine {
        let mut e = Engine::new().unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let profile = root.join("profiles/generic/profile.json");
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
        e.properties = crate::properties::Store::verified(
            &profile,
            &root.join("device/device.json"),
            json["apk_sha256"].as_str().unwrap(),
        )
        .unwrap()
        .0;
        e
    }

    #[test]
    fn initializes_layout_serialization_and_runtime_once() {
        let mut e = fixture();
        assert!(initialize(&mut e).is_err());
        classes::initialize_engine(&mut e, MAP, 1).unwrap();
        let fields = &e.java_methods.classes[MAP].fields;
        for (key, expected) in [
            ("SIZECTL", 52),
            ("TRANSFERINDEX", 56),
            ("BASECOUNT", 40),
            ("CELLSBUSY", 48),
            ("CELLVALUE", 8),
        ] {
            assert_eq!(fields[&(key.into(), "J".into())], Value::Long(expected));
        }
        for (key, expected) in [("ABASE", 12), ("ASHIFT", 2), ("NCPU", 8), ("MOVED", -1)] {
            assert_eq!(fields[&(key.into(), "I".into())], Value::Int(expected));
        }
        let Value::Reference(array) = fields[&(
            "serialPersistentFields".into(),
            "[Ljava/io/ObjectStreamField;".into(),
        )] else {
            panic!()
        };
        assert_eq!(arrays::length(&e, array).unwrap(), 3);
        for (idx, (name, ty)) in [
            (
                "segments",
                "[Ljava/util/concurrent/ConcurrentHashMap$Segment;",
            ),
            ("segmentMask", "I"),
            ("segmentShift", "I"),
        ]
        .into_iter()
        .enumerate()
        {
            let id = arrays::get_reference(&e, array, idx as i32).unwrap();
            let mirror = types::resolve(&mut e, MAP, ty).unwrap();
            let literal = e
                .intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            let record = &e.java_instances.values[&id];
            for (key, desc, expected) in [
                ("name", "Ljava/lang/String;", literal),
                ("type", "Ljava/lang/Class;", mirror),
            ] {
                assert_eq!(
                    record.fields[&("java/io/ObjectStreamField".into(), key.into(), desc.into())],
                    Value::Reference(expected)
                );
            }
        }
        for owner in [
            CELL,
            "java/util/concurrent/locks/LockSupport",
            "java/util/concurrent/ConcurrentHashMap$ReservationNode",
            "java/util/concurrent/ConcurrentHashMap$Segment",
        ] {
            assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
        }
        let count = e.java_instances.values.len();
        classes::initialize_engine(&mut e, MAP, 1).unwrap();
        assert_eq!(e.java_instances.values.len(), count);
    }

    #[test]
    fn no_device_cannot_publish_a_guessed_processor_count() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            classes::initialize_engine(&mut e, MAP, 1),
            Err(Error::DeviceProfile(_))
        ));
        let fields = &e.java_methods.classes[MAP].fields;
        assert_eq!(fields[&("NCPU".into(), "I".into())], Value::Int(0));
        assert_eq!(
            fields[&(
                "serialPersistentFields".into(),
                "[Ljava/io/ObjectStreamField;".into()
            )],
            Value::Reference(0)
        );
    }

    fn new_map(e: &mut Engine) -> u64 {
        let owner = format!("L{MAP};");
        let object = instances::allocate(e, MAP, &owner).unwrap();
        assert!(constructors::invoke(
            e,
            &MemberReference {
                owner,
                name: "<init>".into(),
                descriptor: "()V".into()
            },
            object
        )
        .unwrap());
        object
    }

    #[test]
    fn properties_borrow_defaults_and_keep_the_inherited_hashtable_empty() {
        let mut e = fixture();
        let owner = "java/util/Properties";
        let descriptor = "Ljava/util/Properties;";
        let mut parent = 0;
        let mut maps = std::collections::HashSet::new();
        for (signature, capacity, control) in [
            ("()V", None, 16),
            ("(Ljava/util/Properties;)V", None, 16),
            ("(I)V", Some(12), 32),
        ] {
            let id = instances::allocate(&mut e, owner, descriptor).unwrap();
            let ctor = MemberReference {
                owner: descriptor.into(),
                name: "<init>".into(),
                descriptor: signature.into(),
            };
            let defaults = if signature.contains("Ljava") {
                parent
            } else {
                0
            };
            let argument = match capacity {
                Some(n) => Some(Value::Int(n)),
                None if defaults != 0 => Some(Value::Reference(defaults)),
                None => None,
            };
            assert!(constructors::invoke_argument(&mut e, &ctor, id, argument).unwrap());
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, instances::Construction::Complete);
            assert!(obj.constructed_owners.contains("java/util/Dictionary"));
            assert_eq!(
                obj.fields[&(
                    "java/util/Hashtable".into(),
                    "loadFactor".into(),
                    "F".into()
                )],
                Value::FloatBits(0)
            );
            assert_eq!(
                obj.fields[&(
                    "java/util/Hashtable".into(),
                    "table".into(),
                    "[Ljava/util/Hashtable$HashtableEntry;".into()
                )],
                Value::Reference(0)
            );
            assert_eq!(
                obj.fields[&(owner.into(), "defaults".into(), descriptor.into())],
                Value::Reference(defaults)
            );
            let Value::Reference(map) =
                obj.fields[&(owner.into(), "map".into(), format!("L{MAP};"))]
            else {
                panic!()
            };
            assert!(maps.insert(map));
            assert_eq!(
                e.java_instances.values[&map].fields[&(MAP.into(), "sizeCtl".into(), "I".into())],
                Value::Int(control)
            );
            parent = id;
        }
    }
    #[test]
    fn default_constructor_defers_table_allocation() {
        let mut e = fixture();
        let object = new_map(&mut e);
        let instance = &e.java_instances.values[&object];
        assert_eq!(instance.construction, instances::Construction::Complete);
        assert!(instance
            .constructed_owners
            .contains("java/util/AbstractMap"));
        assert_eq!(
            instance.fields[&(MAP.into(), "table".into(), format!("[L{MAP}$Node;"))],
            Value::Reference(0)
        );
        assert_eq!(
            instance.fields[&(MAP.into(), "sizeCtl".into(), "I".into())],
            Value::Int(0)
        );
    }

    #[test]
    fn capacity_constructor_rounds_after_java_float_division_and_defers_allocation() {
        let mut e = fixture();
        let ctor = MemberReference {
            owner: format!("L{MAP};"),
            name: "<init>".into(),
            descriptor: "(I)V".into(),
        };
        for (requested, control) in [
            (0, 2),
            (1, 2),
            (2, 4),
            (3, 8),
            (8, 16),
            (11, 16),
            (12, 32),
            (12_582_912, 33_554_432),
            (i32::MAX, 1 << 30),
        ] {
            let id = instances::allocate(&mut e, MAP, &ctor.owner).unwrap();
            assert!(constructors::invoke_with_int(&mut e, &ctor, id, requested).unwrap());
            let map = &e.java_instances.values[&id];
            assert_eq!(
                map.fields[&(MAP.into(), "sizeCtl".into(), "I".into())],
                Value::Int(control)
            );
            assert_eq!(
                map.fields[&(MAP.into(), "table".into(), format!("[L{MAP}$Node;"))],
                Value::Reference(0)
            );
        }
        let id = instances::allocate(&mut e, MAP, &ctor.owner).unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            constructors::invoke_with_int(&mut e, &ctor, id, -1)
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        assert_eq!(
            e.java_instances.values[&id].construction,
            instances::Construction::Failed
        );
    }
    #[test]
    fn empty_table_still_checks_key_before_lookup() {
        use crate::java::map_lookup::get;
        let mut e = fixture();
        let map = new_map(&mut e);
        let key = e.new_string("absent").unwrap();
        assert_eq!(get(&mut e, map, key).unwrap(), 0);
        let Err(Error::UncaughtJavaException { object }) = get(&mut e, map, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        assert!(get(&mut e, map, map).is_err());
    }

    #[test]
    fn published_chain_distinguishes_collisions_and_matches_equal_string_contents() {
        use crate::java::map_lookup::get;
        const NODE: &str = "java/util/concurrent/ConcurrentHashMap$Node";
        const NODE_TYPE: &str = "Ljava/util/concurrent/ConcurrentHashMap$Node;";
        // All three keys have hashCode 2_031_744 and spread 2_031_775.
        fn node(e: &mut Engine, key: u64, val: u64, next: u64) -> u64 {
            let id = instances::allocate(e, MAP, NODE_TYPE).unwrap();
            let instance = e.java_instances.values.get_mut(&id).unwrap();
            for (name, ty, value) in [
                ("hash", "I", Value::Int(2_031_775)),
                ("key", "Ljava/lang/Object;", Value::Reference(key)),
                ("val", "Ljava/lang/Object;", Value::Reference(val)),
                ("next", NODE_TYPE, Value::Reference(next)),
            ] {
                *instance
                    .fields
                    .get_mut(&(NODE.into(), name.into(), ty.into()))
                    .unwrap() = value;
            }
            instance.construction = instances::Construction::Complete;
            id
        }

        let mut e = fixture();
        let map = new_map(&mut e);
        let [first, second, absent, equal] =
            ["AaAa", "BBBB", "AaBB", "BBBB"].map(|s| e.new_string(s).unwrap());
        assert_ne!(second, equal);
        for key in [first, second, absent, equal] {
            assert_eq!(crate::strings::hash_code(&mut e, key).unwrap(), 2_031_744);
        }
        let [left, right] = ["left", "right"].map(|s| e.new_string(s).unwrap());
        let tail = node(&mut e, second, right, 0);
        let head = node(&mut e, first, left, tail);
        let descriptor = format!("[{NODE_TYPE}");
        let table = arrays::allocate(&mut e, MAP, &descriptor, 16).unwrap();
        arrays::put_reference(&mut e, table, 15, head).unwrap();
        fields::write_instance(
            &mut e,
            MAP,
            "initTable",
            &MemberReference {
                owner: format!("L{MAP};"),
                name: "table".into(),
                descriptor,
            },
            2,
            map,
            Operand::Reference(table),
        )
        .unwrap();

        for (query, expected) in [(first, left), (second, right), (equal, right), (absent, 0)] {
            assert_eq!(get(&mut e, map, query).unwrap(), expected);
        }
    }
}
