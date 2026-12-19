//! Android 16 `HashSet` on the managed heap.
//!
//! The set is backed by the engine's own table keyed on the element's identity
//! as Java sees it: two distinct `String` objects with equal contents are one
//! element, because equality runs through `hashCode`/`equals` rather than
//! through the object identity. Iterating reports the elements in insertion
//! order, which is a legal order for `HashSet` and keeps runs reproducible.
//!
//! Source: Android 16 libcore `HashSet.java`, `HashMap.java`.
mod iteration;
pub(in crate::java) use iteration::Iterations;
pub(in crate::java) mod linked;
pub(in crate::java) mod snapshot;
use super::{cow::singleton, Returned};
use crate::java::{
    arrays,
    constructors::throwable,
    fields::{self, Operand},
    instances::Construction,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
use std::collections::HashMap;

pub(in crate::java) const SET: &str = "java/util/HashSet";
const BACKING: &str = "[Ljava/lang/Object;";
/// A bounded element count keeps a runaway guest loop from growing the table
/// without limit. A real device's `HashSet` has no such bound; this is the
/// engine's resource guard, reported explicitly rather than silently capped.
const MAX_ELEMENTS: usize = 1 << 20;

/// `java/util/Set` declares the interface method the guest invokes through it;
/// the engine answers it on a `HashSet` receiver.
const INTERFACE: &str = "java/util/Set";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[(&str, &str, u32)] = if owner == SET {
        &[
            ("<init>", "()V", 1),
            ("add", "(Ljava/lang/Object;)Z", 1),
            ("addAll", "(Ljava/util/Collection;)Z", 1),
            ("contains", "(Ljava/lang/Object;)Z", 1),
            ("remove", "(Ljava/lang/Object;)Z", 1),
            ("size", "()I", 1),
            ("isEmpty", "()Z", 1),
            ("clear", "()V", 1),
            ("iterator", "()Ljava/util/Iterator;", 1),
        ]
    } else if owner == INTERFACE {
        // public abstract, the shape an interface declaration carries.
        &[
            ("iterator", "()Ljava/util/Iterator;", 0x401),
            ("addAll", "(Ljava/util/Collection;)Z", 0x401),
            ("add", "(Ljava/lang/Object;)Z", 0x401),
            ("contains", "(Ljava/lang/Object;)Z", 0x401),
            ("remove", "(Ljava/lang/Object;)Z", 0x401),
            ("size", "()I", 0x401),
            ("isEmpty", "()Z", 0x401),
        ]
    } else if owner == "java/util/Collection" {
        &[
            ("add", "(Ljava/lang/Object;)Z", 0x401),
            ("remove", "(Ljava/lang/Object;)Z", 0x401),
            ("size", "()I", 0x401),
            ("isEmpty", "()Z", 0x401),
        ]
    } else if owner == "java/lang/Iterable" {
        &[("iterator", "()Ljava/util/Iterator;", 0x401)]
    } else if matches!(owner, iteration::BASE | iteration::LINKED_BASE) {
        &[("hasNext", "()Z", 0x11)]
    } else if matches!(owner, iteration::KEY | iteration::LINKED_KEY) {
        &[("next", "()Ljava/lang/Object;", 0x11)]
    } else {
        &[]
    };
    methods
        .iter()
        .map(|(name, descriptor, access_flags)| Method {
            name: (*name).into(),
            descriptor: (*descriptor).into(),
            access_flags: *access_flags,
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    let Some(method) = definitions(owner).find(|m| m.name == name && m.descriptor == desc) else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == method.access_flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("untrusted set method".into()));
    }
    Ok(true)
}

// String payloads can contain every UTF-16 code unit, so they cannot
// safely share an untagged key space with object handles (including null).
#[derive(Eq, Hash, PartialEq)]
enum Key {
    Text(std::sync::Arc<[u16]>),
    Identity(u64),
}

fn key(e: &Engine, object: u64) -> Result<Key, Error> {
    if strings::is_string(e, object) {
        Ok(Key::Text(strings::contents(e, object)?))
    } else {
        Ok(Key::Identity(object))
    }
}

/// The elements of a modeled collection, in the order it iterates.
fn order_of_collection(e: &mut Engine, collection: u64) -> Result<Vec<u64>, Error> {
    let class = e
        .java_instances
        .values
        .get(&collection)
        .filter(|instance| instance.construction == Construction::Complete)
        .map(|instance| instance.class.clone())
        .ok_or_else(|| Error::InvalidJavaObject("unknown collection".into()))?;
    if e.java_methods
        .classes
        .get(&class)
        .is_none_or(|c| c.source.is_some() || c.bootstrap_shape.is_none())
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "collection iteration on {class}"
        )));
    }
    match class.as_str() {
        "java/util/Collections$EmptyList" => return Ok(Vec::new()),
        singleton::LIST => return Ok(vec![singleton::element(e, collection)?]),
        SET | linked::CLASS | "java/util/Collections$EmptySet" => {
            return snapshot::elements(e, collection)
        }
        "java/util/ArrayList" => return crate::java::array_list::contents(e, collection),
        _ => {}
    }
    for (name, owner) in [
        ("a", "java/util/Arrays$ArrayList"),
        ("array", "java/util/concurrent/CopyOnWriteArrayList"),
    ] {
        if class != owner {
            continue;
        }
        let Operand::Reference(table) = fields::read_instance(
            e,
            owner,
            &MemberReference {
                owner: format!("L{owner};"),
                name: name.into(),
                descriptor: BACKING.into(),
            },
            2,
            collection,
        )?
        else {
            return Err(Error::InvalidJavaField("expected collection array".into()));
        };
        let len = arrays::length(e, table)?;
        let mut out = Vec::with_capacity(len);
        for index in 0..len {
            out.push(arrays::get_reference(e, table, index as i32)?);
        }
        return Ok(out);
    }
    Err(Error::InvalidJavaMethod(format!(
        "unsupported addAll source {class}"
    )))
}

/// Add every element of `collection` that the set does not already hold.
fn add_all(
    e: &mut Engine,
    id: u64,
    collection: u64,
    current: &[u64],
    table: &mut HashMap<Key, u64>,
) -> Result<Returned, Error> {
    if collection == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/NullPointerException", 0)?,
        });
    }
    let source = order_of_collection(e, collection)?;
    let mut next = current.to_vec();
    let mut changed = false;
    for element in source {
        let identity = key(e, element)?;
        if table.contains_key(&identity) {
            continue;
        }
        if next.len() >= MAX_ELEMENTS {
            return Err(Error::Allocation("set element budget exceeded".into()));
        }
        table.insert(identity, element);
        next.push(element);
        changed = true;
    }
    if changed {
        republish(e, id, &next);
    }
    Ok(Returned::Word(u32::from(changed)))
}

/// Publish the element order for `id`.
///
/// The table lives in the engine rather than on the instance: a DEX `new`
/// leaves the receiver `Allocated` until `<init>` starts, and writing an
/// instance field in that state is rejected. `HashMap`'s declaration stays
/// untouched as well; this models the set's element identity directly.
fn republish(e: &mut Engine, id: u64, order: &[u64]) {
    // Only structural changes reach republish. A clear counts even if empty.
    let old = e.hash_set_elements.get(&id).map_or(0, Vec::len);
    e.java_methods
        .set_iteration
        .changed(id, order.len().saturating_sub(old).max(1));
    e.hash_set_elements.insert(id, order.to_vec());
}

fn order(e: &Engine, id: u64) -> Vec<u64> {
    e.hash_set_elements.get(&id).cloned().unwrap_or_default()
}

/// Whether this model answers `target` for receiver `id`.
///
/// A subclass of `HashSet` reaches it whenever it does not override the method
/// itself. A `Running` receiver is the normal case inside its own constructor:
/// `super()` has returned, so the `HashSet` part is initialized and a virtual
/// call on `this` dispatches to `HashSet`'s method. ART marks the receiver
/// initialized once the superclass constructor returns (`method_verifier.cc`,
/// `MarkRefsAsInitialized`); that is not the same thing as the whole object
/// being `Complete`.
fn models_receiver(
    e: &mut Engine,
    caller: &str,
    owner: &str,
    target: &MemberReference,
    id: u64,
) -> Result<bool, Error> {
    let Some(instance) = e.java_instances.values.get(&id) else {
        return Ok(false);
    };
    let ready = match instance.construction {
        Construction::Complete => true,
        Construction::Running(tid) => {
            tid == e.current_tid && instance.constructed_owners.contains(SET)
        }
        Construction::Allocated | Construction::Failed => false,
    };
    if !ready {
        return Ok(false);
    }
    let class = instance.class.clone();
    if class == SET && owner == SET {
        return Ok(true);
    }
    if !crate::java::assignability::subtype(e, &class, SET)? {
        return Ok(false);
    }
    // Resolve along the receiver's own hierarchy the way ART's vtable lookup
    // does. A subclass that declares this method with a real body has to run it
    // rather than fall into this model.
    let (declaring, _) = crate::java::linking::virtual_method(
        e,
        caller,
        target,
        id,
        if owner == SET {
            crate::java::linking::Dispatch::Virtual
        } else {
            crate::java::linking::Dispatch::Interface
        },
    )?;
    Ok(declaring == SET)
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[super::Register],
) -> Result<Option<Returned>, Error> {
    invoke_call(e, SET, target, id, args, false)
}

pub(in crate::java) fn invoke_call(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[super::Register],
    interface: bool,
) -> Result<Option<Returned>, Error> {
    if let Some(result) = iteration::invoke(e, caller, target, id, args, interface)? {
        return Ok(Some(result));
    }
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == linked::CLASS)
    {
        return linked::invoke(e, caller, target, id, args, interface);
    }
    // An interface call names `java/util/Set`; the receiver still has to be a
    // `HashSet` for the engine to answer it.
    let owner = crate::java::classes::name(&target.owner)?;
    if !matches!(owner.as_str(), SET | INTERFACE | "java/util/Collection")
        || !declared(e, &owner, &target.name, &target.descriptor)?
    {
        return Ok(None);
    }
    if matches!(owner.as_str(), INTERFACE | "java/util/Collection") != interface {
        return Ok(None);
    }
    if !models_receiver(e, caller, &owner, target, id)? {
        return Ok(None);
    }
    let current = order(e, id);
    let mut table = HashMap::new();
    for element in &current {
        table.insert(key(e, *element)?, *element);
    }
    let argument = match args {
        [] => None,
        [super::Register::Reference(object)] => Some(*object),
        [super::Register::Word(0)] => Some(0),
        _ => return Err(Error::InvalidJavaMethod("set method arguments".into())),
    };
    let result = match target.name.as_str() {
        "<init>" | "clear" => {
            republish(e, id, &[]);
            Returned::Void
        }
        "size" => Returned::Word(current.len() as u32),
        "isEmpty" => Returned::Word(u32::from(current.is_empty())),
        "addAll" => {
            let collection = argument
                .ok_or_else(|| Error::InvalidJavaMethod("set collection expected".into()))?;
            add_all(e, id, collection, &current, &mut table)?
        }
        "add" | "contains" | "remove" => {
            let object =
                argument.ok_or_else(|| Error::InvalidJavaMethod("set element expected".into()))?;
            let found = table.get(&key(e, object)?);
            let present = found.is_some();
            match target.name.as_str() {
                "contains" => Returned::Word(u32::from(present)),
                "add" => {
                    if present {
                        Returned::Word(0)
                    } else {
                        if current.len() >= MAX_ELEMENTS {
                            return Err(Error::Allocation("set element budget exceeded".into()));
                        }
                        let mut next = current.clone();
                        next.push(object);
                        republish(e, id, &next);
                        Returned::Word(1)
                    }
                }
                _ => {
                    if let Some(found) = found {
                        let mut next = current;
                        next.retain(|item| item != found);
                        republish(e, id, &next);
                        Returned::Word(1)
                    } else {
                        Returned::Word(0)
                    }
                }
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bytecode::Register, classes::RuntimeClass, instances, source::Source};
    use droidvm_apk::dex::Class;
    use std::sync::Arc;

    fn target(name: &str, descriptor: &str) -> MemberReference {
        MemberReference {
            owner: format!("L{SET};"),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn child(e: &mut Engine, overriding: bool) -> u64 {
        let name = if overriding {
            "test/OverridingSet"
        } else {
            "test/SetChild"
        };
        let methods = if overriding {
            // const/4 v0, #0; return v0. v1 = this, v2 = element.
            let mut method = crate::java::bytecode::tests::method(3, &[0x0012, 0x000f]);
            method.name = "add".into();
            method.descriptor = "(Ljava/lang/Object;)Z".into();
            method.access_flags = 1;
            method.code.as_mut().unwrap().incoming = 2;
            vec![method]
        } else {
            vec![]
        };
        let mut class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{SET};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods,
        })
        .unwrap();
        class.source = Some(Arc::new(
            Source::from_bytes("classes2.dex".into(), crate::java::tests::minimal_dex()).unwrap(),
        ));
        e.java_methods.classes.insert(name.into(), class);
        instances::allocate(e, "test/Caller", &format!("L{name};")).unwrap()
    }

    fn add(e: &mut Engine, id: u64) -> Result<Option<Returned>, Error> {
        let element = e.new_string("element").unwrap();
        invoke(
            e,
            &target("add", "(Ljava/lang/Object;)Z"),
            id,
            &[Register::Reference(element)],
        )
    }

    #[test]
    fn complete_hash_set_deduplicates_distinct_strings_by_contents() {
        let mut e = Engine::new().unwrap();
        let id = instances::allocate(&mut e, "test/Caller", "Ljava/util/HashSet;").unwrap();
        e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
        let first = e.new_string("same contents").unwrap();
        let second = e.new_string("same contents").unwrap();
        assert_ne!(first, second);
        let add = target("add", "(Ljava/lang/Object;)Z");
        let size = target("size", "()I");
        assert_eq!(
            invoke(&mut e, &add, id, &[Register::Reference(first)]).unwrap(),
            Some(Returned::Word(1))
        );
        assert_eq!(
            invoke(&mut e, &size, id, &[]).unwrap(),
            Some(Returned::Word(1))
        );
        assert_eq!(
            invoke(&mut e, &add, id, &[Register::Reference(second)]).unwrap(),
            Some(Returned::Word(0))
        );
        assert_eq!(
            invoke(&mut e, &size, id, &[]).unwrap(),
            Some(Returned::Word(1))
        );
    }

    #[test]
    fn running_child_with_constructed_hash_set_accepts_inherited_add() {
        let mut e = Engine::new().unwrap();
        let id = child(&mut e, false);
        let instance = e.java_instances.values.get_mut(&id).unwrap();
        instance.construction = Construction::Running(e.current_tid);
        instance.constructed_owners.insert(SET.into());
        assert_eq!(add(&mut e, id).unwrap(), Some(Returned::Word(1)));
    }

    #[test]
    fn running_child_without_constructed_hash_set_is_rejected() {
        let mut e = Engine::new().unwrap();
        let id = child(&mut e, false);
        e.java_instances.values.get_mut(&id).unwrap().construction =
            Construction::Running(e.current_tid);
        assert_eq!(add(&mut e, id).unwrap(), None);
    }

    #[test]
    fn child_running_on_another_thread_is_rejected() {
        let mut e = Engine::new().unwrap();
        let id = child(&mut e, false);
        let instance = e.java_instances.values.get_mut(&id).unwrap();
        instance.construction = Construction::Running(e.current_tid.wrapping_add(1));
        instance.constructed_owners.insert(SET.into());
        assert_eq!(add(&mut e, id).unwrap(), None);
    }

    #[test]
    fn allocated_and_failed_receivers_are_rejected() {
        let mut e = Engine::new().unwrap();
        let id = child(&mut e, false);
        for construction in [Construction::Allocated, Construction::Failed] {
            e.java_instances.values.get_mut(&id).unwrap().construction = construction;
            assert_eq!(add(&mut e, id).unwrap(), None);
        }
    }

    #[test]
    fn complete_child_override_is_not_intercepted() {
        let mut e = Engine::new().unwrap();
        let id = child(&mut e, true);
        e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
        assert_eq!(add(&mut e, id).unwrap(), None);
    }

    #[test]
    fn complete_unrelated_receiver_is_rejected() {
        let mut e = Engine::new().unwrap();
        let id = instances::allocate(&mut e, "test/Caller", "Ljava/util/ArrayList;").unwrap();
        e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
        assert_eq!(add(&mut e, id).unwrap(), None);
    }
}
