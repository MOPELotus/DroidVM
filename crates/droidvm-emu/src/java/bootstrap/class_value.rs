//! Android 16 ClassValue.java:200,255–261,377–378 and Reference.java:53,64.
use crate::java::{
    constructors,
    fields::{self, Operand},
    instances,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const CV: &str = "java/lang/ClassValue";
const REF: &str = "java/lang/ref/Reference";
const ENTRY_ARRAY: &str = "[Ljava/lang/ClassValue$Entry;";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const OBJECT: &str = "Ljava/lang/Object;";

pub(super) fn store(
    e: &mut Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
    value: Operand,
) -> Result<(), Error> {
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let kind = match descriptor {
        "Z" => 3,
        "I" | "F" => 0,
        "J" | "D" => 1,
        _ => 2,
    };
    fields::write(e, owner, "<clinit>", &target, kind, value)
}

// Method.java creates a stateless comparator in its static initializer.
pub(super) fn reflection_method(e: &mut Engine) -> Result<(), Error> {
    let id =
        constructors::class_value::construct(e, &["java/lang/reflect/Method$1"], |_, _, _| Ok(()))?;
    store(
        e,
        "java/lang/reflect/Method",
        "ORDER_BY_SIGNATURE",
        "Ljava/util/Comparator;",
        Operand::Reference(id),
    )
}

pub(super) fn reference(e: &mut Engine) -> Result<(), Error> {
    for name in ["disableIntrinsic", "slowPathEnabled"] {
        store(e, REF, name, "Z", Operand::Word(0))?;
    }
    Ok(())
}
pub(in crate::java) fn new_default(
    e: &mut Engine,
    owner: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    let id = instances::allocate(e, owner, descriptor)?;
    let target = MemberReference {
        owner: descriptor.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    if !constructors::invoke(e, &target, id)? {
        return Err(Error::JavaLinkingUnavailable(format!(
            "missing bootstrap constructor for {descriptor}"
        )));
    }
    Ok(id)
}
pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    super::shapes::set_array(e, CV, "EMPTY_CACHE", ENTRY_ARRAY, 1)?;
    for (name, ty) in [("nextHashCode", ATOMIC), ("CRITICAL_SECTION", OBJECT)] {
        let object = new_default(e, CV, ty)?;
        store(e, CV, name, ty, Operand::Reference(object))?;
    }
    let singleton = super::unsafe_singleton::get(e, CV)?;
    store(
        e,
        CV,
        "UNSAFE",
        "Ljdk/internal/misc/Unsafe;",
        Operand::Reference(singleton),
    )
}

const ENTRY: &str = "java/lang/ClassValue$Entry";
pub(super) fn initialize_entry(e: &mut Engine) -> Result<(), Error> {
    // Android 16 Class.java:4003 always returns false for desiredAssertionStatus.
    // Resolving the class literal does not initialize the enclosing class.
    crate::java::types::resolve(e, ENTRY, "Ljava/lang/ClassValue;")?;
    e.intern_class(CV)?;
    store(e, ENTRY, "$assertionsDisabled", "Z", Operand::Word(1))?;
    let dead = constructors::class_value::entry(e, None)?;
    store(
        e,
        ENTRY,
        "DEAD_ENTRY",
        "Ljava/lang/ClassValue$Entry;",
        Operand::Reference(dead),
    )
}

pub(super) fn initialize_enum(e: &mut Engine) -> Result<(), Error> {
    let cache = constructors::class_value::enum_cache(e)?;
    store(
        e,
        "java/lang/Enum",
        "sharedConstants",
        "Ljava/lang/ClassValue;",
        Operand::Reference(cache),
    )
}

pub(super) fn initialize_enum_constants<const N: usize>(
    e: &mut Engine,
    owner: &str,
    labels: [&str; N],
) -> Result<(), Error> {
    use crate::java::arrays;
    let ty = format!("[L{owner};");
    let mut values = [0; N];
    for (ordinal, name) in labels.into_iter().enumerate() {
        let id = constructors::class_value::enum_constant(e, owner, name, ordinal as i32)?;
        store(e, owner, name, &ty[1..], Operand::Reference(id))?;
        values[ordinal] = id;
    }
    let array = arrays::allocate(e, owner, &ty, N as i32)?;
    for (index, id) in values.into_iter().enumerate() {
        arrays::put_reference(e, array, index as i32, id)?;
    }
    store(e, owner, "$VALUES", &ty, Operand::Reference(array))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        arrays,
        classes::{self, State},
        instances::Construction,
        values::Value,
    };
    #[test]
    fn entry_initializes_weak_base_and_dead_sentinel_without_outer_class() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, ENTRY, 1).unwrap();
        assert_eq!(e.java_methods.classes[CV].state, State::Uninitialized);
        let class = &e.java_methods.classes[ENTRY];
        assert_eq!(
            class.fields[&("$assertionsDisabled".into(), "Z".into())],
            Value::Boolean(true)
        );
        let Value::Reference(id) =
            class.fields[&("DEAD_ENTRY".into(), "Ljava/lang/ClassValue$Entry;".into())]
        else {
            panic!()
        };
        let entry = &e.java_instances.values[&id];
        assert_eq!(entry.construction, Construction::Complete);
        for owner in [
            "java/lang/Object",
            REF,
            "java/lang/ref/WeakReference",
            ENTRY,
        ] {
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
            assert!(entry.constructed_owners.contains(owner));
        }
        for ((owner, _, _), v) in &entry.fields {
            if owner == REF || owner == ENTRY {
                assert_eq!(*v, Value::Reference(0));
            }
        }
        classes::initialize_engine(&mut e, ENTRY, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[ENTRY].fields
                [&("DEAD_ENTRY".into(), "Ljava/lang/ClassValue$Entry;".into())],
            Value::Reference(id)
        );
    }

    #[test]
    fn reference_resets_runtime_switches_before_weak_reference() {
        let mut e = Engine::new().unwrap();
        for n in ["disableIntrinsic", "slowPathEnabled"] {
            let c = e.java_methods.classes.get_mut(REF).unwrap();
            assert!(
                !c.definition
                    .fields
                    .iter()
                    .find(|f| f.name == n)
                    .unwrap()
                    .initial_value_explicit
            );
            c.fields
                .insert((n.into(), "Z".into()), Value::Boolean(true));
        }
        classes::initialize_engine(&mut e, "java/lang/ref/WeakReference", 1).unwrap();
        let base = &e.java_methods.classes[REF];
        assert_eq!(base.state, State::Initialized);
        for n in ["disableIntrinsic", "slowPathEnabled"] {
            assert_eq!(base.fields[&(n.into(), "Z".into())], Value::Boolean(false));
        }
    }
    #[test]
    fn class_value_cache_has_one_empty_slot_without_initializing_entry() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, CV, 1).unwrap();
        let c = &e.java_methods.classes[CV];
        let get = |n: &str, t: &str| {
            let Value::Reference(id) = c.fields[&(n.into(), t.into())] else {
                panic!()
            };
            id
        };
        let array = get("EMPTY_CACHE", ENTRY_ARRAY);
        assert_eq!(arrays::length(&e, array).unwrap(), 1);
        assert_eq!(arrays::get_reference(&e, array, 0).unwrap(), 0);
        let entry = &e.java_methods.classes["java/lang/ClassValue$Entry"];
        assert_eq!(entry.state, State::Uninitialized);
        assert_eq!(
            entry.fields[&("$assertionsDisabled".into(), "Z".into())],
            Value::Boolean(false)
        );
        let counter = &e.java_instances.values[&get("nextHashCode", ATOMIC)];
        assert_eq!(counter.construction, Construction::Complete);
        assert_eq!(
            counter.fields[&(
                "java/util/concurrent/atomic/AtomicInteger".into(),
                "value".into(),
                "I".into()
            )],
            Value::Int(0)
        );
        let lock = &e.java_instances.values[&get("CRITICAL_SECTION", OBJECT)];
        assert_eq!(lock.class, "java/lang/Object");
        assert_eq!(lock.construction, Construction::Complete);
        assert_eq!(
            c.fields[&("HASH_INCREMENT".into(), "I".into())],
            Value::Int(0x61c8_8647)
        );
        assert_eq!(
            c.fields[&("HASH_MASK".into(), "I".into())],
            Value::Int(0x3fff_ffff)
        );
        let singleton = get("UNSAFE", "Ljdk/internal/misc/Unsafe;");
        assert_eq!(
            singleton,
            super::super::unsafe_singleton::get(&mut e, CV).unwrap()
        );
        let cursor = e.objects.next;
        classes::initialize_engine(&mut e, CV, 1).unwrap();
        assert_eq!(cursor, e.objects.next);
    }
}
