//! Object field access through real JNI lookup and access slots, with private fixture fields.
use crate::java::{
    arrays,
    classes::RuntimeClass,
    instances::{self, Construction},
    values::Value,
};
use crate::{jni, Engine, Error, RegisterARM64};
use droidvm_apk::dex::{Class, Field, InitialValue};

const BASE: &str = "fixture/Base";
const CHILD: &str = "fixture/Child";
const OTHER: &str = "fixture/Other";
const LINK: &str = "Lfixture/Base;";
const LABEL: &str = "Ljava/lang/String;";

fn field(name: &str, descriptor: &str, is_static: bool) -> Field {
    Field {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: if is_static { 0x0a } else { 0x02 },
        is_static,
        initial_value: is_static.then_some(if descriptor == "I" {
            InitialValue::Int(17)
        } else {
            InitialValue::Null
        }),
        initial_value_explicit: is_static,
    }
}

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    for (class, parent) in [
        (BASE, "java/lang/Object"),
        (CHILD, BASE),
        (OTHER, "java/lang/Object"),
    ] {
        // Other has the same declarations as Base, but unrelated storage.
        let mut fields = vec![field("label", LABEL, false)];
        if class != CHILD {
            fields.extend([
                field("link", LINK, false),
                field("list", "[Lfixture/Base;", false),
                field("number", "I", false),
                field("shared", LINK, true),
                field("total", "I", true),
            ]);
        }
        let definition = Class {
            name: format!("L{class};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields,
            methods: vec![],
        };
        e.java_methods
            .classes
            .insert(class.into(), RuntimeClass::new(definition).unwrap());
    }
    e
}

fn object(e: &mut Engine, class: &str) -> u64 {
    let id = instances::allocate(e, BASE, &format!("L{class};")).unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}

fn invoke(e: &mut Engine, slot: u32, receiver: u64, arg: u64, value: u64) -> Result<u64, Error> {
    let (env, _) = jni::install_env(e)?;
    e.set_ret(env)?;
    e.uc.reg_write(RegisterARM64::X1, receiver)?;
    e.uc.reg_write(RegisterARM64::X2, arg)?;
    e.uc.reg_write(RegisterARM64::X3, value)?;
    jni::validate_env(e)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn lookup(e: &mut Engine, slot: u32, class: &str, name: &str, descriptor: &str) -> u64 {
    let mirror = e.intern_class(class).unwrap();
    let names = format!("{name}\0{descriptor}\0");
    let ptr = e.alloc_data(names.len() as u64, 8).unwrap();
    e.write(ptr, names.as_bytes()).unwrap();
    let id = invoke(e, slot, mirror, ptr, ptr + name.len() as u64 + 1).unwrap();
    assert_ne!(id, 0);
    id
}

#[test]
fn volatile_long_and_reference_survive_attached_thread_switches() {
    use crate::java::monitor_tests::attach_child;
    const OWNER: &str = "fixture/Publication";
    const BITS: u64 = 0xabcd_0123_4567_89ef;
    for is_static in [false, true] {
        let mut e = fixture();
        jni::start_main(&mut e).unwrap();
        let mut epoch = field("epoch", "J", is_static);
        epoch.initial_value = is_static.then_some(InitialValue::Long(0));
        epoch.access_flags |= 0x40;
        let mut link = field("link", LINK, is_static);
        link.access_flags |= 0x40;
        super::tests::install(&mut e, OWNER, "java/lang/Object", &[], 1, vec![epoch, link]);
        let (query, get_object, get_long) = if is_static {
            (144, 145, 151)
        } else {
            (94, 95, 101)
        };
        let epoch = lookup(&mut e, query, OWNER, "epoch", "J");
        let link = lookup(&mut e, query, OWNER, "link", LINK);
        let owner = if is_static {
            e.intern_class(OWNER).unwrap()
        } else {
            object(&mut e, OWNER)
        };
        let receiver = invoke(&mut e, 21, owner, 0, 0).unwrap();
        let child = object(&mut e, CHILD);
        let local = invoke(&mut e, 25, child, 0, 0).unwrap();
        invoke(&mut e, get_object + 9, receiver, link, local).unwrap();
        // The field holds the object identity after the writer deletes its local handle.
        invoke(&mut e, 23, local, 0, 0).unwrap();
        invoke(&mut e, get_long + 9, receiver, epoch, BITS).unwrap();

        attach_child(&mut e, 0);
        assert_ne!(e.current_tid, e.process_id);
        assert_eq!(invoke(&mut e, get_long, receiver, epoch, 0).unwrap(), BITS);
        assert_eq!(
            invoke(&mut e, get_object, receiver, link, 0).unwrap(),
            child
        );
        let wrong = object(&mut e, OTHER);
        assert!(invoke(&mut e, get_object + 9, receiver, link, wrong).is_err());
        assert_eq!(
            invoke(&mut e, get_object, receiver, link, 0).unwrap(),
            child
        );
        invoke(&mut e, get_object + 9, receiver, link, 0).unwrap();
        invoke(&mut e, get_long + 9, receiver, epoch, !BITS).unwrap();

        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(e.current_tid, e.process_id);
        assert_eq!(invoke(&mut e, get_long, receiver, epoch, 0).unwrap(), !BITS);
        assert_eq!(invoke(&mut e, get_object, receiver, link, 0).unwrap(), 0);
        invoke(&mut e, 22, receiver, 0, 0).unwrap();
    }
}

#[test]
fn private_inherited_references_accept_subtypes_and_remain_per_instance() {
    let mut e = fixture();
    let a = object(&mut e, CHILD);
    let b = object(&mut e, BASE);
    let other = object(&mut e, OTHER);
    let link = lookup(&mut e, 94, CHILD, "link", LINK);
    assert_eq!(lookup(&mut e, 94, BASE, "link", LINK), link);
    assert_eq!(invoke(&mut e, 95, a, link, 0).unwrap(), 0);
    invoke(&mut e, 104, a, link, a).unwrap();
    assert_eq!(invoke(&mut e, 95, b, link, 0).unwrap(), 0);
    assert_eq!(
        e.java_instances.values[&a].fields[&(BASE.into(), "link".into(), LINK.into())],
        Value::Reference(a)
    );
    for invalid in [other, u64::MAX] {
        assert!(invoke(&mut e, 104, a, link, invalid).is_err());
        assert_eq!(invoke(&mut e, 95, a, link, 0).unwrap(), a);
    }
    invoke(&mut e, 104, a, link, 0).unwrap();
    assert_eq!(invoke(&mut e, 95, a, link, 0).unwrap(), 0);
}

#[test]
fn shadowed_private_fields_preserve_declaring_identity_on_the_same_receiver() {
    let mut e = fixture();
    let child = object(&mut e, CHILD);
    let left = lookup(&mut e, 94, BASE, "label", LABEL);
    let right = lookup(&mut e, 94, CHILD, "label", LABEL);
    assert_ne!(left, right);
    let first = e.new_string("same").unwrap();
    let second = e.new_string("same").unwrap();
    assert_ne!(first, second);
    invoke(&mut e, 104, child, left, first).unwrap();
    invoke(&mut e, 104, child, right, second).unwrap();
    assert!(invoke(&mut e, 104, child, right, child).is_err());
    assert_eq!(invoke(&mut e, 95, child, left, 0).unwrap(), first);
    assert_eq!(invoke(&mut e, 95, child, right, 0).unwrap(), second);
}

#[test]
fn reference_array_fields_check_component_assignability_before_replacing_storage() {
    let mut e = fixture();
    let owner = object(&mut e, BASE);
    let field = lookup(&mut e, 94, BASE, "list", "[Lfixture/Base;");
    let children = arrays::allocate(&mut e, BASE, "[Lfixture/Child;", 1).unwrap();
    invoke(&mut e, 104, owner, field, children).unwrap();
    for descriptor in ["[I", "[Lfixture/Other;", "[Ljava/lang/Object;"] {
        let array = arrays::allocate(&mut e, BASE, descriptor, 1).unwrap();
        assert!(invoke(&mut e, 104, owner, field, array).is_err());
        assert_eq!(invoke(&mut e, 95, owner, field, 0).unwrap(), children);
    }
}

#[test]
fn inherited_static_access_updates_only_the_declaring_class_and_accepts_null() {
    let mut e = fixture();
    let child = e.intern_class(CHILD).unwrap();
    let base = e.intern_class(BASE).unwrap();
    let shared = lookup(&mut e, 144, CHILD, "shared", LINK);
    assert_eq!(lookup(&mut e, 144, BASE, "shared", LINK), shared);
    let value = object(&mut e, CHILD);
    let wrong = object(&mut e, OTHER);
    assert_eq!(invoke(&mut e, 145, child, shared, 0).unwrap(), 0);
    invoke(&mut e, 154, child, shared, value).unwrap();
    let key = ("shared".into(), LINK.into());
    assert_eq!(
        e.java_methods.classes[BASE].fields[&key],
        Value::Reference(value)
    );
    assert!(!e.java_methods.classes[CHILD].fields.contains_key(&key));
    for invalid in [wrong, u64::MAX] {
        assert!(invoke(&mut e, 154, base, shared, invalid).is_err());
        assert_eq!(invoke(&mut e, 145, base, shared, 0).unwrap(), value);
    }
    invoke(&mut e, 154, base, shared, 0).unwrap();
    assert_eq!(invoke(&mut e, 145, child, shared, 0).unwrap(), 0);
}

#[test]
fn wrong_receivers_staticness_primitive_and_unknown_ids_never_mutate_storage() {
    let mut e = fixture();
    let value = object(&mut e, BASE);
    let other = object(&mut e, OTHER);
    let mirror = e.intern_class(BASE).unwrap();
    let unrelated = e.intern_class(OTHER).unwrap();
    let instance = lookup(&mut e, 94, BASE, "link", LINK);
    let shared = lookup(&mut e, 144, BASE, "shared", LINK);
    let number = lookup(&mut e, 94, BASE, "number", "I");
    let total = lookup(&mut e, 144, BASE, "total", "I");
    invoke(&mut e, 104, value, instance, value).unwrap();
    invoke(&mut e, 154, mirror, shared, value).unwrap();
    for (get, set, target, id, wrong, scalar) in [
        (95, 104, value, instance, shared, number),
        (145, 154, mirror, shared, instance, total),
    ] {
        for bad in [0, u64::MAX, wrong, scalar, value] {
            assert!(invoke(&mut e, get, target, bad, 0).is_err());
            assert!(invoke(&mut e, set, target, bad, 0).is_err());
        }
        for bad in [0, other, unrelated, if get == 95 { mirror } else { value }] {
            assert!(invoke(&mut e, get, bad, id, 0).is_err());
            assert!(invoke(&mut e, set, bad, id, 0).is_err());
        }
    }
    assert_eq!(invoke(&mut e, 95, value, instance, 0).unwrap(), value);
    assert_eq!(invoke(&mut e, 145, mirror, shared, 0).unwrap(), value);
    assert_eq!(
        e.java_instances.values[&value].fields[&(BASE.into(), "number".into(), "I".into())],
        Value::Int(0)
    );
    assert_eq!(
        e.java_methods.classes[BASE].fields[&("total".into(), "I".into())],
        Value::Int(17)
    );
    assert_eq!(e.unknown_slots, Vec::<u32>::new());
}
