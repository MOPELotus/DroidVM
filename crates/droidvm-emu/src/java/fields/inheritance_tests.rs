//! Synthetic DEX field references whose symbolic owner can differ from storage.
use super::tests::install;
use super::*;
use crate::java::{classes::State, instances};
use droidvm_apk::dex::{Field, InitialValue};
use Operand::Word;

const BASE: &str = "pkg/Base";
const CHILD: &str = "pkg/Child";
const CALLER: &str = "pkg/Peer";

fn field(name: &str, seed: Option<i32>) -> Field {
    Field {
        name: name.into(),
        descriptor: "I".into(),
        access_flags: if seed.is_some() { 9 } else { 1 },
        is_static: seed.is_some(),
        initial_value: seed.map(InitialValue::Int),
        initial_value_explicit: seed.is_some(),
    }
}

fn target(owner: &str, name: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: "I".into(),
    }
}

fn hierarchy(child_fields: Vec<Field>) -> Engine {
    let mut e = Engine::new().unwrap();
    install(
        &mut e,
        BASE,
        "java/lang/Object",
        vec![field("shared", Some(7)), field("value", None)],
    );
    install(&mut e, CHILD, BASE, child_fields);
    e
}

fn receiver(e: &mut Engine) -> u64 {
    let object = instances::allocate(e, CALLER, "Lpkg/Child;").unwrap();
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = instances::Construction::Complete;
    object
}

#[test]
fn either_first_static_access_through_the_child_initializes_only_the_base() {
    let child = target(CHILD, "shared");
    let base = target(BASE, "shared");
    for read_first in [false, true] {
        let mut e = hierarchy(vec![]);
        if read_first {
            assert_eq!(read(&mut e, CALLER, &child, 0).unwrap(), Word(7));
            assert_eq!(e.java_methods.classes[BASE].state, State::Initialized);
        }
        write(&mut e, CALLER, "run", &child, 0, Word(31)).unwrap();
        assert_eq!(e.java_methods.classes[BASE].state, State::Initialized);
        assert_eq!(read(&mut e, CALLER, &base, 0).unwrap(), Word(31));
        assert_eq!(read(&mut e, CALLER, &child, 0).unwrap(), Word(31));
        let class = &e.java_methods.classes[CHILD];
        assert_eq!(class.state, State::Uninitialized);
        assert!(!class.static_values_applied);
        assert!(class.fields.is_empty());
    }
}

#[test]
fn inherited_instance_reference_reads_and_writes_the_base_slot_on_each_receiver() {
    let mut e = hierarchy(vec![]);
    let first = receiver(&mut e);
    let second = receiver(&mut e);
    let base = target(BASE, "value");
    let child = target(CHILD, "value");
    write_instance(&mut e, CALLER, "run", &child, 0, first, Word(17)).unwrap();
    assert_eq!(
        read_instance(&mut e, CALLER, &base, 0, first).unwrap(),
        Word(17)
    );
    write_instance(&mut e, CALLER, "run", &base, 0, first, Word(23)).unwrap();
    assert_eq!(
        read_instance(&mut e, CALLER, &child, 0, first).unwrap(),
        Word(23)
    );
    assert_eq!(
        read_instance(&mut e, CALLER, &child, 0, second).unwrap(),
        Word(0)
    );
    let fields = &e.java_instances.values[&first].fields;
    assert_eq!(
        fields[&(BASE.into(), "value".into(), "I".into())],
        Value::Int(23)
    );
    assert!(!fields.contains_key(&(CHILD.into(), "value".into(), "I".into())));
}

#[test]
fn hiding_preserves_two_static_slots_and_two_instance_slots_on_one_receiver() {
    let mut e = hierarchy(vec![field("shared", Some(8)), field("value", None)]);
    let object = receiver(&mut e);
    for (owner, n) in [(BASE, 10), (CHILD, 20)] {
        write(&mut e, CALLER, "run", &target(owner, "shared"), 0, Word(n)).unwrap();
        write_instance(
            &mut e,
            CALLER,
            "run",
            &target(owner, "value"),
            0,
            object,
            Word(n + 1),
        )
        .unwrap();
    }
    for (owner, n) in [(BASE, 10), (CHILD, 20)] {
        assert_eq!(
            read(&mut e, CALLER, &target(owner, "shared"), 0).unwrap(),
            Word(n)
        );
        assert_eq!(
            read_instance(&mut e, CALLER, &target(owner, "value"), 0, object).unwrap(),
            Word(n + 1)
        );
    }
}

#[test]
fn wrong_staticness_at_the_child_blocks_reads_and_writes_to_matching_base_fields() {
    let mut e = hierarchy(vec![field("value", Some(8)), field("shared", None)]);
    let shared = target(CHILD, "shared");
    let value = target(CHILD, "value");
    assert!(read(&mut e, CALLER, &shared, 0).is_err());
    assert!(write(&mut e, CALLER, "run", &shared, 0, Word(99)).is_err());
    for owner in [BASE, CHILD] {
        assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
    }
    let object = receiver(&mut e);
    assert!(read_instance(&mut e, CALLER, &value, 0, object).is_err());
    assert!(write_instance(&mut e, CALLER, "run", &value, 0, object, Word(99)).is_err());
    assert_eq!(
        read(&mut e, CALLER, &target(BASE, "shared"), 0).unwrap(),
        Word(7)
    );
    assert_eq!(
        read_instance(&mut e, CALLER, &target(BASE, "value"), 0, object).unwrap(),
        Word(0)
    );
    assert_eq!(read(&mut e, CALLER, &value, 0).unwrap(), Word(8));
    assert_eq!(
        read_instance(&mut e, CALLER, &shared, 0, object).unwrap(),
        Word(0)
    );
}

fn interfaces(e: &mut Engine, name: &str, parents: &[&str]) {
    let class = e.java_methods.classes.get_mut(name).unwrap();
    let def = std::sync::Arc::get_mut(&mut class.definition).unwrap();
    if name != CHILD {
        def.access_flags = 0x601;
    }
    def.interfaces = parents.iter().map(|p| format!("L{p};")).collect();
}

#[test]
fn static_interface_lookup_is_depth_first_before_superclass_and_checks_final_writes() {
    let mut e = hierarchy(vec![]);
    for (name, seed) in [("pkg/Root", 11), ("pkg/Second", 22)] {
        let mut constant = field("shared", Some(seed));
        constant.access_flags |= 16;
        install(&mut e, name, "java/lang/Object", vec![constant]);
        interfaces(&mut e, name, &[]);
    }
    install(&mut e, "pkg/First", "java/lang/Object", vec![]);
    interfaces(&mut e, "pkg/First", &["pkg/Root"]);
    interfaces(&mut e, CHILD, &["pkg/First", "pkg/Second"]);
    let reference = target(CHILD, "shared");
    assert!(write(&mut e, CHILD, "run", &reference, 0, Word(77)).is_err());
    assert_eq!(
        e.java_methods.classes["pkg/Root"].state,
        State::Uninitialized
    );
    assert_eq!(read(&mut e, CALLER, &reference, 0).unwrap(), Word(11));
    assert_eq!(e.java_methods.classes["pkg/Root"].state, State::Initialized);
    for name in [BASE, CHILD, "pkg/First", "pkg/Second"] {
        assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
    }
}

#[test]
fn interface_cycle_cannot_fall_back_to_a_superclass_field() {
    let mut e = hierarchy(vec![]);
    for (name, parent) in [("pkg/A", "pkg/B"), ("pkg/B", "pkg/A")] {
        install(&mut e, name, "java/lang/Object", vec![]);
        interfaces(&mut e, name, &[parent]);
    }
    interfaces(&mut e, CHILD, &["pkg/A"]);
    assert!(matches!(
        read(&mut e, CALLER, &target(CHILD, "shared"), 0),
        Err(Error::InvalidJavaField(_))
    ));
    assert_eq!(e.java_methods.classes[BASE].state, State::Uninitialized);
}
