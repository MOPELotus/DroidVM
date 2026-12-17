//! Android 16 ArrayList.java:238–252,488–505. Internal, single-threaded
//! access to exact bootstrap `ArrayList` instances.
use super::{arrays, bootstrap, instances::Construction, is_reference_or_null, values::Value};
use crate::{Engine, Error};

const LIST: &str = "java/util/ArrayList";
const BASE: &str = "java/util/AbstractList";
const ARRAY: &str = "[Ljava/lang/Object;";

pub(super) const ADD: &str = "(Ljava/lang/Object;)Z";

pub(super) fn definition(owner: &str) -> Option<droidvm_apk::dex::Method> {
    let access_flags = match owner {
        "java/util/List" => 0x401,
        LIST => 1,
        _ => return None,
    };
    Some(droidvm_apk::dex::Method {
        name: "add".into(),
        descriptor: ADD.into(),
        access_flags,
        code: None,
    })
}

pub(super) fn new(e: &mut Engine) -> Result<u64, Error> {
    bootstrap::new_default(e, LIST, "Ljava/util/ArrayList;")
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

fn key(owner: &str, name: &str, ty: &str) -> (String, String, String) {
    (owner.into(), name.into(), ty.into())
}

struct Storage {
    data: u64,
    size: i32,
    capacity: usize,
    mod_count: i32,
}

fn storage(e: &Engine, id: u64) -> Result<Storage, Error> {
    if !e.java_methods.classes.get(LIST).is_some_and(|class| {
        class.source.is_none()
            && matches!(
                class
                    .bootstrap_shape
                    .as_ref()
                    .map(|shape| shape.initializer),
                Some(bootstrap::shapes::Initializer::ArrayListEmptyArrays)
            )
    }) {
        return Err(invalid("missing bootstrap ArrayList"));
    }
    let fields = &e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == LIST && v.construction == Construction::Complete)
        .ok_or_else(|| invalid("expected a constructed ArrayList"))?
        .fields;
    let (Some(&Value::Reference(data)), Some(&Value::Int(size)), Some(&Value::Int(mod_count))) = (
        fields.get(&key(LIST, "elementData", ARRAY)),
        fields.get(&key(LIST, "size", "I")),
        fields.get(&key(BASE, "modCount", "I")),
    ) else {
        return Err(invalid("invalid ArrayList fields"));
    };
    let capacity = arrays::length(e, data)?;
    if arrays::descriptor(e, data) != Some(ARRAY) || size < 0 || size as usize > capacity {
        return Err(invalid("invalid ArrayList size or backing array"));
    }
    Ok(Storage {
        data,
        size,
        capacity,
        mod_count,
    })
}

pub(super) fn indexed_storage(e: &Engine, id: u64) -> Result<(u64, i32), Error> {
    let list = storage(e, id)?;
    Ok((list.data, list.size))
}

// ArraysSupport.java:695,738–762, minimum growth and preferred half-capacity growth.
fn next_capacity(old: i32, growth: i32) -> Result<i32, Error> {
    const SOFT_MAX: i32 = i32::MAX - 8;
    let minimum = old
        .checked_add(growth)
        .ok_or_else(|| invalid("ArrayList capacity overflow"))?;
    Ok(old
        .checked_add((old >> 1).max(growth))
        .filter(|&n| n <= SOFT_MAX)
        .unwrap_or_else(|| minimum.max(SOFT_MAX)))
}

// Android 16 ArrayList.java:375–377 calls Arrays.copyOf on the live prefix.
// The new Object[] must not alias any storage returned by a guest collection.
fn copy_storage(e: &mut Engine, array: u64, size: i32) -> Result<u64, Error> {
    super::classes::initialize_engine(e, "java/util/Arrays", e.current_tid)?;
    let copy = arrays::allocate(e, LIST, ARRAY, size)?;
    for i in 0..size {
        let value = arrays::get_reference(e, array, i)?;
        arrays::put_reference(e, copy, i, value)?;
    }
    Ok(copy)
}

// Android 16 ArrayList.java:187–199. Only an exact ArrayList guarantees
// that toArray has already produced a fresh Object[] of the correct size.
pub(super) fn initialize_from_collection(
    e: &mut Engine,
    id: u64,
    source: u64,
) -> Result<(), Error> {
    use super::constructors::assign;
    let (result, size) = collection_snapshot(e, source)?;
    assign(e, id, LIST, "size", "I", Value::Int(size))?;
    let data = if size == 0 {
        let Some(&Value::Reference(empty)) = e.java_methods.classes[LIST]
            .fields
            .get(&("EMPTY_ELEMENTDATA".into(), ARRAY.into()))
        else {
            return Err(invalid("missing ArrayList empty storage"));
        };
        empty
    } else if e.java_instances.values[&source].class == LIST {
        result
    } else {
        copy_storage(e, result, size)?
    };
    assign(e, id, LIST, "elementData", ARRAY, Value::Reference(data))
}

fn collection_snapshot(e: &mut Engine, source: u64) -> Result<(u64, i32), Error> {
    use super::constructors::throwable;
    if source == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let result = super::bytecode::collection_array(e, source)?;
    if result == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    if !super::assignability::reference(e, result, ARRAY)? {
        return Err(invalid("Collection.toArray returned a non-reference array"));
    }
    let size = i32::try_from(arrays::length(e, result)?)
        .map_err(|_| invalid("collection array exceeds Java length"))?;
    Ok((result, size))
}

// Android 16 ArrayList.java:758–771. Snapshot before touching the destination,
// including for self-add. Even an empty bulk add invalidates existing iterators.
fn add_all(e: &mut Engine, id: u64, source: u64) -> Result<bool, Error> {
    let (array, count) = collection_snapshot(e, source)?;
    let list = storage(e, id)?;
    e.java_instances.values.get_mut(&id).unwrap().fields.insert(
        key(BASE, "modCount", "I"),
        Value::Int(list.mod_count.wrapping_add(1)),
    );
    if count == 0 {
        return Ok(false);
    }
    let size = list
        .size
        .checked_add(count)
        .ok_or_else(|| invalid("ArrayList capacity overflow"))?;
    let data = if size as usize > list.capacity {
        let new = grow(e, &list, size)?;
        e.java_instances
            .values
            .get_mut(&id)
            .unwrap()
            .fields
            .insert(key(LIST, "elementData", ARRAY), Value::Reference(new));
        new
    } else {
        list.data
    };
    for i in 0..count {
        let item = arrays::get_reference(e, array, i)?;
        arrays::put_reference(e, data, list.size + i, item)?;
    }
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .fields
        .insert(key(LIST, "size", "I"), Value::Int(size));
    Ok(true)
}

fn grow(e: &mut Engine, list: &Storage, minimum: i32) -> Result<u64, Error> {
    // Only the zero-argument constructor's shared array starts at ten.
    let capacity = if list.capacity == 0 {
        let Some(&Value::Reference(default)) = e.java_methods.classes[LIST]
            .fields
            .get(&("DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(), ARRAY.into()))
        else {
            return Err(invalid("missing ArrayList default storage"));
        };
        if list.data == default {
            minimum.max(10)
        } else {
            minimum
        }
    } else {
        let old = i32::try_from(list.capacity)
            .map_err(|_| invalid("oversized ArrayList backing array"))?;
        next_capacity(old, minimum - old)?
    };
    let copy = arrays::allocate(e, LIST, ARRAY, capacity)?;
    for index in 0..list.size {
        let item = arrays::get_reference(e, list.data, index)?;
        arrays::put_reference(e, copy, index, item)?;
    }
    Ok(copy)
}

pub(super) fn append(e: &mut Engine, id: u64, item: u64) -> Result<(), Error> {
    let list = storage(e, id)?;
    if !is_reference_or_null(e, item)
        || e.java_instances.values.get(&item).is_some_and(|v| {
            v.construction != Construction::Complete
                && v.construction != Construction::Running(e.current_tid)
        })
    {
        return Err(invalid("invalid ArrayList item"));
    }
    // add increments modCount before attempting to grow.
    e.java_instances.values.get_mut(&id).unwrap().fields.insert(
        key(BASE, "modCount", "I"),
        Value::Int(list.mod_count.wrapping_add(1)),
    );
    let data = if list.size as usize == list.capacity {
        let copy = grow(
            e,
            &list,
            list.size
                .checked_add(1)
                .ok_or_else(|| invalid("ArrayList overflow"))?,
        )?;
        e.java_instances
            .values
            .get_mut(&id)
            .unwrap()
            .fields
            .insert(key(LIST, "elementData", ARRAY), Value::Reference(copy));
        copy
    } else {
        list.data
    };
    arrays::put_reference(e, data, list.size, item)?;
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .fields
        .insert(key(LIST, "size", "I"), Value::Int(list.size + 1));
    Ok(())
}

// Android 16 ArrayList.java:702–732. Search using the argument's equals,
// then shift only the suffix and drop the stale final reference.
pub(super) fn remove_first(e: &mut Engine, id: u64, item: u64) -> Result<bool, Error> {
    let list = storage(e, id)?;
    for index in 0..list.size {
        let element = arrays::get_reference(e, list.data, index)?;
        let equal = search_equals(e, item, element)?;
        if storage(e, id)?.mod_count != list.mod_count {
            return Err(Error::JavaLinkingUnavailable(
                "reentrant ArrayList mutation during removal".into(),
            ));
        }
        if !equal {
            continue;
        }
        fast_remove(e, id, &list, index)?;
        return Ok(true);
    }
    Ok(false)
}

// ArrayList.java:726–732. Both overloads remove from the same backing array.
fn fast_remove(e: &mut Engine, id: u64, list: &Storage, index: i32) -> Result<(), Error> {
    let size = list.size - 1;
    let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
    fields.insert(
        key(BASE, "modCount", "I"),
        Value::Int(list.mod_count.wrapping_add(1)),
    );
    for dst in index..size {
        let next = arrays::get_reference(e, list.data, dst + 1)?;
        arrays::put_reference(e, list.data, dst, next)?;
    }
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .fields
        .insert(key(LIST, "size", "I"), Value::Int(size));
    arrays::put_reference(e, list.data, size, 0)
}

// Android 16 ArrayList.java:738–743. clear() increments modCount even
// for an empty list and retains the backing array.
pub(super) fn clear(e: &mut Engine, id: u64) -> Result<(), Error> {
    let list = storage(e, id)?;
    let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
    fields.insert(
        key(BASE, "modCount", "I"),
        Value::Int(list.mod_count.wrapping_add(1)),
    );
    fields.insert(key(LIST, "size", "I"), Value::Int(0));
    for index in 0..list.size {
        arrays::put_reference(e, list.data, index, 0)?;
    }
    Ok(())
}

pub(super) fn contents(e: &Engine, id: u64) -> Result<Vec<u64>, Error> {
    let list = storage(e, id)?;
    let mut items = Vec::new();
    items
        .try_reserve_exact(list.size as usize)
        .map_err(|_| Error::Allocation("ArrayList contents".into()))?;
    for index in 0..list.size {
        items.push(arrays::get_reference(e, list.data, index)?);
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_append_snapshots_before_growth_and_invalidates_once_per_call() {
        use super::super::bytecode::{Register, Returned};
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let other = new(&mut e).unwrap();
        let target = droidvm_apk::dex::MemberReference {
            owner: "Ljava/util/List;".into(),
            name: "addAll".into(),
            descriptor: "(Ljava/util/Collection;)Z".into(),
        };
        let call = |e: &mut Engine, source| {
            invoke(e, LIST, &target, id, &[Register::Reference(source)], true)
        };
        assert!(matches!(call(&mut e, other), Ok(Some(Returned::Word(0)))));
        assert_eq!(storage(&e, id).unwrap().mod_count, 1);
        for _ in 0..4 {
            append(&mut e, other, id).unwrap();
        }
        append(&mut e, other, 0).unwrap();
        append(&mut e, other, other).unwrap();
        assert!(matches!(call(&mut e, other), Ok(Some(Returned::Word(1)))));
        let first = contents(&e, other).unwrap();
        assert_eq!(contents(&e, id).unwrap(), first);
        assert_eq!(storage(&e, id).unwrap().capacity, 10);
        assert!(matches!(call(&mut e, id), Ok(Some(Returned::Word(1)))));
        assert_eq!(contents(&e, id).unwrap(), first.repeat(2));
        let list = storage(&e, id).unwrap();
        assert_eq!((list.size, list.capacity, list.mod_count), (12, 15, 3));
        assert!(matches!(
            call(&mut e, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(storage(&e, id).unwrap().mod_count, 3);
    }

    #[test]
    fn remove_first_compares_by_value_and_clears_one_slot_without_reallocating() {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let a = e.new_string("item").unwrap();
        let b = e.new_string("item").unwrap();
        assert_ne!(a, b);
        for value in [0, a, id, b] {
            append(&mut e, id, value).unwrap();
        }
        let data = storage(&e, id).unwrap().data;
        assert!(remove_first(&mut e, id, b).unwrap());
        assert_eq!(contents(&e, id).unwrap(), [0, id, b]);
        assert_eq!(arrays::get_reference(&e, data, 3).unwrap(), 0);
        assert!(remove_first(&mut e, id, 0).unwrap());
        assert!(!remove_first(&mut e, id, 0).unwrap());
        assert_eq!(contents(&e, id).unwrap(), [id, b]);
        let list = storage(&e, id).unwrap();
        assert_eq!((list.data, list.size, list.mod_count), (data, 2, 6));
    }

    #[test]
    fn appends_keep_order_identity_and_only_replace_full_arrays() {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let other = new(&mut e).unwrap();
        let mut previous = storage(&e, id).unwrap().data;
        assert_eq!(previous, storage(&e, other).unwrap().data);
        assert!(e.java_instances.values[&id]
            .constructed_owners
            .contains(BASE));
        let string = e.new_string("item").unwrap();
        let mut expected = Vec::new();
        for n in 1..=16 {
            let item = [string, 0, id, string][(n - 1) as usize % 4];
            append(&mut e, id, item).unwrap();
            expected.push(item);
            let list = storage(&e, id).unwrap();
            assert_eq!((list.size, list.mod_count), (n, n));
            assert_eq!(list.data != previous, matches!(n, 1 | 11 | 16));
            assert_eq!(
                list.capacity,
                match n {
                    1..=10 => 10,
                    11..=15 => 15,
                    _ => 22,
                }
            );
            assert_eq!(contents(&e, id).unwrap(), expected);
            previous = list.data;
        }
        assert_eq!(arrays::get_reference(&e, previous, 16).unwrap(), 0);
        assert_eq!(contents(&e, other).unwrap(), Vec::<u64>::new());
        assert_eq!(storage(&e, other).unwrap().capacity, 0);
    }

    #[test]
    fn nondefault_empty_array_grows_by_one_and_mod_count_wraps() {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let empty = e.java_methods.classes[LIST].fields
            [&("EMPTY_ELEMENTDATA".into(), ARRAY.into())]
            .clone();
        let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
        fields.insert(key(LIST, "elementData", ARRAY), empty);
        fields.insert(key(BASE, "modCount", "I"), Value::Int(i32::MAX));
        append(&mut e, id, 0).unwrap();
        let list = storage(&e, id).unwrap();
        assert_eq!((list.capacity, list.mod_count), (1, i32::MIN));
        assert_eq!(contents(&e, id).unwrap(), [0]);
        assert_eq!(next_capacity(i32::MAX - 20, 1).unwrap(), i32::MAX - 8);
        assert_eq!(next_capacity(i32::MAX - 1, 1).unwrap(), i32::MAX);
        assert!(next_capacity(i32::MAX, 1).is_err());
    }

    #[test]
    fn rejects_wrong_receivers_invalid_references_and_impossible_size() {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let raw = crate::java::instances::allocate(&mut e, LIST, "Ljava/util/ArrayList;").unwrap();
        for invalid in [0, raw, e.new_string("other").unwrap()] {
            assert!(append(&mut e, invalid, id).is_err());
            assert!(contents(&e, invalid).is_err());
        }
        assert!(append(&mut e, id, u64::MAX).is_err());
        assert!(append(&mut e, id, raw).is_err());
        assert_eq!(storage(&e, id).unwrap().mod_count, 0);
        for size in [-1, 1] {
            e.java_instances
                .values
                .get_mut(&id)
                .unwrap()
                .fields
                .insert(key(LIST, "size", "I"), Value::Int(size));
            assert!(contents(&e, id).is_err());
            assert!(append(&mut e, id, 0).is_err());
        }
    }
}

#[test]
fn capacity_constructor_shares_zero_but_allocates_positive_and_rejects_negative() {
    use crate::java::{constructors, instances};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    let ctor = |descriptor: &str| MemberReference {
        owner: "Ljava/util/ArrayList;".into(),
        name: "<init>".into(),
        descriptor: descriptor.into(),
    };
    let construct = |e: &mut Engine, descriptor: &str, capacity: Option<i32>| {
        let target = ctor(descriptor);
        let id = instances::allocate(e, LIST, &target.owner).unwrap();
        let result = match capacity {
            None => constructors::invoke(e, &target, id),
            Some(n) => constructors::invoke_with_int(e, &target, id, n),
        };
        (id, result)
    };
    let storage_of = |e: &Engine, id: u64| storage(e, id).unwrap();

    // The two empty sentinels stay distinct: grow() picks 10 for the no-arg
    // one and 1 for the explicit zero, which only identity can tell apart.
    let (default, built) = construct(&mut e, "()V", None);
    assert!(built.unwrap());
    let (zero, built) = construct(&mut e, "(I)V", Some(0));
    assert!(built.unwrap());
    assert_ne!(
        storage_of(&e, default).data,
        storage_of(&e, zero).data,
        "()V and (0)V must not share"
    );
    assert_eq!(storage_of(&e, default).capacity, 0);

    // A positive capacity allocates a real array of exactly that length.
    for capacity in [1, 8, 10] {
        let (id, built) = construct(&mut e, "(I)V", Some(capacity));
        assert!(built.unwrap(), "capacity {capacity}");
        let s = storage_of(&e, id);
        assert_eq!(s.capacity, capacity as usize);
        assert_eq!(s.size, 0);
        assert_eq!(s.mod_count, 0);
        for index in 0..capacity {
            assert_eq!(arrays::get_reference(&e, s.data, index).unwrap(), 0);
        }
        // Two positive constructions never share a backing array.
        let (other, built) = construct(&mut e, "(I)V", Some(capacity));
        assert!(built.unwrap());
        assert_ne!(s.data, storage_of(&e, other).data);
    }
    // Explicit zero shares the sentinel across constructions.
    let (again, built) = construct(&mut e, "(I)V", Some(0));
    assert!(built.unwrap());
    assert_eq!(storage_of(&e, again).data, storage_of(&e, zero).data);

    // A negative capacity throws with the signed value in the message and
    // leaves the receiver failed rather than constructed.
    for capacity in [-1, i32::MIN] {
        let (id, built) = construct(&mut e, "(I)V", Some(capacity));
        let Err(Error::UncaughtJavaException { object }) = built else {
            panic!("capacity {capacity} must throw")
        };
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Failed
        );
        let message = e.java_instances.values[&object]
            .fields
            .get(&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            ))
            .cloned()
            .expect("exception message");
        let Value::Reference(message) = message else {
            panic!("message is not a String")
        };
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, message).unwrap()).unwrap(),
            format!("Illegal Capacity: {capacity}")
        );
    }
}

#[test]
fn explicit_capacity_drives_the_real_grow_sequence() {
    use crate::java::{constructors, instances};
    use droidvm_apk::dex::MemberReference;

    let mut e = Engine::new().unwrap();
    let target = MemberReference {
        owner: "Ljava/util/ArrayList;".into(),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    let id = instances::allocate(&mut e, LIST, &target.owner).unwrap();
    assert!(constructors::invoke_with_int(&mut e, &target, id, 8).unwrap());
    let first = storage(&e, id).unwrap().data;
    let item = e.new_string("x").unwrap();
    // The first eight appends fit the declared capacity without replacing it.
    for expected in 1..=8_usize {
        append(&mut e, id, item).unwrap();
        let s = storage(&e, id).unwrap();
        assert_eq!(s.data, first);
        assert_eq!(s.size as usize, expected);
        assert_eq!(s.capacity, 8);
    }
    // The ninth grows to 12 and keeps the earlier references in order.
    append(&mut e, id, item).unwrap();
    let s = storage(&e, id).unwrap();
    assert_ne!(s.data, first);
    assert_eq!(s.capacity, 12);
    assert_eq!(s.size, 9);
    assert_eq!(s.mod_count, 9);
    assert!(contents(&e, id).unwrap().into_iter().all(|v| v == item));
    // An explicit zero grows by one at a time, never to the default ten.
    let zero = instances::allocate(&mut e, LIST, &target.owner).unwrap();
    assert!(constructors::invoke_with_int(&mut e, &target, zero, 0).unwrap());
    for expected in 1..=3_usize {
        append(&mut e, zero, item).unwrap();
        let s = storage(&e, zero).unwrap();
        assert_eq!(s.capacity, expected);
        assert_eq!(s.size as usize, expected);
    }
}

const ITR: &str = "java/util/ArrayList$Itr";
fn supports(class: &str, target: &droidvm_apk::dex::MemberReference) -> bool {
    match class {
        ITR => {
            matches!(
                (target.name.as_str(), target.descriptor.as_str()),
                ("hasNext", "()Z") | ("next", "()Ljava/lang/Object;")
            )
        }
        LIST => {
            matches!(
                (target.name.as_str(), target.descriptor.as_str()),
                ("toArray", "()[Ljava/lang/Object;")
                    | ("addAll", "(Ljava/util/Collection;)Z")
                    | ("contains" | "add", "(Ljava/lang/Object;)Z")
                    | ("get" | "remove", "(I)Ljava/lang/Object;")
                    | ("size", "()I")
                    | ("isEmpty", "()Z")
                    | ("clear", "()V")
                    | ("iterator", "()Ljava/util/Iterator;")
            )
        }
        _ => false,
    }
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &droidvm_apk::dex::MemberReference,
    id: u64,
    args: &[super::bytecode::Register],
    interface: bool,
) -> Result<Option<super::bytecode::Returned>, Error> {
    use super::{
        bytecode::{synchronized_list, Register, Returned},
        linking::{self, Dispatch},
    };
    let Some(class) = e.java_instances.values.get(&id).map(|o| o.class.clone()) else {
        return Ok(None);
    };
    if !supports(&class, target) {
        return Ok(None);
    }
    let (resolved, _) = linking::virtual_method(
        e,
        caller,
        target,
        id,
        if interface {
            Dispatch::Interface
        } else {
            Dispatch::Virtual
        },
    )?;
    if resolved != class {
        return Err(invalid("ArrayList dispatch mismatch"));
    }
    if target.name != "add" {
        synchronized_list::declared(e, &class, &target.name, &target.descriptor)?;
    }
    if class == ITR {
        return iterator_step(e, id, &target.name).map(Some);
    }
    let s = storage(e, id)?;
    match (target.name.as_str(), args) {
        // ArrayList.java:433–436,557–565. Both use Objects.checkIndex against live size.
        ("get" | "remove", [Register::Word(index)]) => {
            let index = *index as i32;
            if !(0..s.size).contains(&index) {
                return Err(Error::UncaughtJavaException {
                    object: super::constructors::throwable::list_bounds(e, index, s.size)?,
                });
            }
            let item = arrays::get_reference(e, s.data, index)?;
            if target.name == "remove" {
                fast_remove(e, id, &s, index)?;
            }
            Ok(Some(Returned::Reference(item)))
        }
        ("size", []) => Ok(Some(Returned::Word(s.size as u32))),
        ("isEmpty", []) => Ok(Some(Returned::Word(u32::from(s.size == 0)))),
        ("toArray", []) => copy_storage(e, s.data, s.size).map(|v| Some(Returned::Reference(v))),
        ("add", [Register::Reference(item)]) => {
            append(e, id, *item)?;
            Ok(Some(Returned::Word(1)))
        }
        ("add", [Register::Word(0)]) => {
            append(e, id, 0)?;
            Ok(Some(Returned::Word(1)))
        }
        ("addAll", [arg]) => {
            let source = match arg {
                Register::Reference(v) => *v,
                Register::Word(0) => 0,
                _ => return Err(invalid("addAll argument")),
            };
            Ok(Some(Returned::Word(u32::from(add_all(e, id, source)?))))
        }
        ("contains", [arg]) => {
            let item = match arg {
                Register::Reference(v) => *v,
                Register::Word(0) => 0,
                _ => return Err(invalid("contains argument")),
            };
            for index in 0..s.size {
                let element = arrays::get_reference(e, s.data, index)?;
                let equal = search_equals(e, item, element)?;
                if equal {
                    return Ok(Some(Returned::Word(1)));
                }
            }
            Ok(Some(Returned::Word(0)))
        }
        ("clear", []) => {
            let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
            fields.insert(
                key(BASE, "modCount", "I"),
                Value::Int(s.mod_count.wrapping_add(1)),
            );
            fields.insert(key(LIST, "size", "I"), Value::Int(0));
            for i in 0..s.size {
                arrays::put_reference(e, s.data, i, 0)?;
            }
            Ok(Some(Returned::Void))
        }
        ("iterator", []) => new_iterator(e, id, &s).map(|it| Some(Returned::Reference(it))),
        _ => Err(invalid("invalid ArrayList operation arguments")),
    }
}

#[test]
fn indexed_removal_moves_only_the_suffix_and_invalidates_after_success() {
    use super::bytecode::{Register, Returned};
    for owner in [LIST, "java/util/List"] {
        let mut e = Engine::new().unwrap();
        let id = new(&mut e).unwrap();
        let a = e.new_string("first").unwrap();
        let b = e.new_string("last").unwrap();
        for item in [a, 0, b] {
            append(&mut e, id, item).unwrap();
        }
        let before = storage(&e, id).unwrap();
        let iterator = new_iterator(&mut e, id, &before).unwrap();
        let target = droidvm_apk::dex::MemberReference {
            owner: format!("L{owner};"),
            name: "remove".into(),
            descriptor: "(I)Ljava/lang/Object;".into(),
        };
        let remove = |e: &mut Engine, index| {
            invoke(
                e,
                LIST,
                &target,
                id,
                &[Register::Word(index)],
                owner != LIST,
            )
        };
        for index in [3, u32::MAX] {
            let Err(Error::UncaughtJavaException { object }) = remove(&mut e, index) else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/IndexOutOfBoundsException"
            );
        }
        assert_eq!(storage(&e, id).unwrap().mod_count, before.mod_count);
        assert_eq!(remove(&mut e, 1).unwrap(), Some(Returned::Reference(0)));
        assert_eq!(contents(&e, id).unwrap(), [a, b]);
        assert_eq!(arrays::get_reference(&e, before.data, 2).unwrap(), 0);
        let Err(Error::UncaughtJavaException { object }) = iterator_step(&mut e, iterator, "next")
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/util/ConcurrentModificationException"
        );
        for item in [a, b] {
            assert_eq!(remove(&mut e, 0).unwrap(), Some(Returned::Reference(item)));
        }
        let after = storage(&e, id).unwrap();
        assert_eq!(after.data, before.data);
        assert_eq!(after.size, 0);
        assert_eq!(after.mod_count, before.mod_count + 3);
    }
}

#[test]
fn get_checks_live_size_and_preserves_reference_identity() {
    use super::bytecode::{Register, Returned};
    let mut e = Engine::new().unwrap();
    let list = new(&mut e).unwrap();
    let item = e.new_string("one").unwrap();
    append(&mut e, list, item).unwrap();
    append(&mut e, list, 0).unwrap();
    for owner in [LIST, "java/util/List"] {
        let target = droidvm_apk::dex::MemberReference {
            owner: format!("L{owner};"),
            name: "get".into(),
            descriptor: "(I)Ljava/lang/Object;".into(),
        };
        let mut get = |index| {
            invoke(
                &mut e,
                LIST,
                &target,
                list,
                &[Register::Word(index)],
                owner != LIST,
            )
        };
        assert_eq!(get(0).unwrap(), Some(Returned::Reference(item)));
        assert_eq!(get(1).unwrap(), Some(Returned::Reference(0)));
        for index in [2, u32::MAX] {
            assert!(matches!(
                get(index),
                Err(Error::UncaughtJavaException { .. })
            ));
        }
    }
}

#[test]
fn list_queries_follow_logical_size_through_all_three_owners() {
    use super::bytecode::Returned;
    let mut e = Engine::new().unwrap();
    let list = new(&mut e).unwrap();
    for n in 0..3 {
        for owner in [LIST, "java/util/List", "java/util/Collection"] {
            for (name, descriptor, expected) in
                [("size", "()I", n), ("isEmpty", "()Z", u32::from(n == 0))]
            {
                let target = droidvm_apk::dex::MemberReference {
                    owner: format!("L{owner};"),
                    name: name.into(),
                    descriptor: descriptor.into(),
                };
                assert_eq!(
                    invoke(&mut e, LIST, &target, list, &[], owner != LIST).unwrap(),
                    Some(Returned::Word(expected))
                );
            }
        }
        append(&mut e, list, 0).unwrap();
    }
}

#[test]
fn iterator_limits_clear_storage_and_fail_fast() {
    use super::bytecode::{Register, Returned};
    use droidvm_apk::dex::MemberReference;
    let mut e = Engine::new().unwrap();
    let list = new(&mut e).unwrap();
    let call = |e: &mut Engine, id, name: &str, desc: &str, args: &[Register]| {
        let owner = if name == "hasNext" || name == "next" {
            "Ljava/util/Iterator;"
        } else {
            "Ljava/util/List;"
        };
        invoke(
            e,
            "java/lang/Object",
            &MemberReference {
                owner: owner.into(),
                name: name.into(),
                descriptor: desc.into(),
            },
            id,
            args,
            true,
        )
    };
    let Returned::Reference(empty) = call(&mut e, list, "iterator", "()Ljava/util/Iterator;", &[])
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    assert!(matches!(
        call(&mut e, empty, "hasNext", "()Z", &[]).unwrap(),
        Some(Returned::Word(0))
    ));
    append(&mut e, list, 0).unwrap();
    let old = storage(&e, list).unwrap();
    let Returned::Reference(it) = call(&mut e, list, "iterator", "()Ljava/util/Iterator;", &[])
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    call(&mut e, list, "clear", "()V", &[]).unwrap();
    let cleared = storage(&e, list).unwrap();
    assert_eq!(cleared.data, old.data);
    assert_eq!(cleared.mod_count, old.mod_count.wrapping_add(1));
    assert_eq!(arrays::get_reference(&e, old.data, 0).unwrap(), 0);
    let Err(Error::UncaughtJavaException { object }) =
        call(&mut e, it, "next", "()Ljava/lang/Object;", &[])
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/util/ConcurrentModificationException"
    );
    let Returned::Reference(it) = call(&mut e, list, "iterator", "()Ljava/util/Iterator;", &[])
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    let Err(Error::UncaughtJavaException { object }) =
        call(&mut e, it, "next", "()Ljava/lang/Object;", &[])
    else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/util/NoSuchElementException"
    );
}

fn iterator_step(e: &mut Engine, id: u64, name: &str) -> Result<super::bytecode::Returned, Error> {
    use super::{bytecode::Returned, constructors::throwable};
    let o = &e.java_instances.values[&id];
    if o.construction != Construction::Complete {
        return Err(invalid("unconstructed ArrayList iterator"));
    }
    let Some(Value::Reference(list)) = o.fields.get(&key(ITR, "this$0", "Ljava/util/ArrayList;"))
    else {
        return Err(invalid("missing iterator list"));
    };
    let read = |name| match o.fields.get(&key(ITR, name, "I")) {
        Some(Value::Int(v)) => Ok(*v),
        _ => Err(invalid("invalid iterator fields")),
    };
    let (cursor, limit, expected) = (read("cursor")?, read("limit")?, read("expectedModCount")?);
    let s = storage(e, *list)?;
    if cursor < 0 || limit < 0 || cursor > limit {
        return Err(invalid("invalid iterator bounds"));
    }
    if name == "hasNext" {
        return Ok(Returned::Word(u32::from(cursor < limit)));
    }
    let exception = if expected != s.mod_count {
        Some("java/util/ConcurrentModificationException")
    } else if cursor >= limit {
        Some("java/util/NoSuchElementException")
    } else if cursor as usize >= s.capacity {
        Some("java/util/ConcurrentModificationException")
    } else {
        None
    };
    if let Some(class) = exception {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, class, 0)?,
        });
    }
    let item = arrays::get_reference(e, s.data, cursor)?;
    let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
    fields.insert(key(ITR, "cursor", "I"), Value::Int(cursor + 1));
    fields.insert(key(ITR, "lastRet", "I"), Value::Int(cursor));
    Ok(Returned::Reference(item))
}

fn search_equals(e: &mut Engine, item: u64, element: u64) -> Result<bool, Error> {
    use super::linking::{self, Dispatch};
    Ok(if item == 0 {
        element == 0
    } else if crate::strings::is_string(e, item) {
        crate::strings::is_string(e, element)
            && crate::strings::contents(e, item)? == crate::strings::contents(e, element)?
    } else {
        let target = droidvm_apk::dex::MemberReference {
            owner: "Ljava/lang/Object;".into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let (owner, _) = linking::virtual_method(e, LIST, &target, item, Dispatch::Virtual)?;
        if owner != "java/lang/Object" {
            use super::bytecode::{host_instance_invoke, Register, Returned};
            let args = [Register::Reference(item), Register::Reference(element)];
            return match host_instance_invoke(e, LIST, &target, &args)? {
                Returned::Word(v) => Ok(v != 0),
                _ => Err(invalid("non-boolean result from equals")),
            };
        }
        item == element
    })
}

fn new_iterator(e: &mut Engine, id: u64, s: &Storage) -> Result<u64, Error> {
    use super::constructors::{assign, class_value::construct};
    super::classes::initialize_engine(e, ITR, e.current_tid)?;
    let it = construct(e, &[ITR], |e, it, _| {
        assign(
            e,
            it,
            ITR,
            "this$0",
            "Ljava/util/ArrayList;",
            Value::Reference(id),
        )?;
        for (name, v) in [
            ("limit", s.size),
            ("cursor", 0),
            ("lastRet", -1),
            ("expectedModCount", s.mod_count),
        ] {
            assign(e, it, ITR, name, "I", Value::Int(v))?;
        }
        Ok(())
    })?;
    Ok(it)
}
