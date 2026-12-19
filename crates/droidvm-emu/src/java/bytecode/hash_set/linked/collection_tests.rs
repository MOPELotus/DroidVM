use super::*;
use crate::java::{array_list, bytecode::hash_set::snapshot, constructors, instances};

fn method(owner: &str, name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn copy(e: &mut Engine, src: u64) -> Result<u64, Error> {
    let id = instances::allocate(e, SET, "Ljava/util/LinkedHashSet;")?;
    assert!(constructors::invoke_argument(
        e,
        &method(CLASS, "<init>", "(Ljava/util/Collection;)V"),
        id,
        Some(Value::Reference(src))
    )?);
    Ok(id)
}

fn call(e: &mut Engine, id: u64, owner: &str, name: &str, key: u64) -> bool {
    let target = method(owner, name, "(Ljava/lang/Object;)Z");
    let arg = if key == 0 {
        Register::Word(0)
    } else {
        Register::Reference(key)
    };
    let result = super::super::invoke_call(
        e,
        "test/Caller",
        &target,
        id,
        &[arg],
        matches!(owner, INTERFACE | COLLECTION),
    )
    .unwrap();
    let Some(Returned::Word(value @ (0 | 1))) = result else {
        panic!("unexpected {name} result {result:?}")
    };
    value != 0
}

#[test]
fn collection_capacity_uses_source_size_before_deduplication() {
    let mut e = Engine::new().unwrap();
    let list = array_list::new(&mut e).unwrap();
    let empty = copy(&mut e, list).unwrap();
    assert_eq!(
        mutation::integer(&e, backing(&e, empty).unwrap(), MAP, "threshold").unwrap(),
        16
    );
    let first = e.new_string("Aa").unwrap();
    let second = e.new_string("BB").unwrap();
    let duplicate = e.new_string("Aa").unwrap();
    for key in [first, 0, second].into_iter().chain([duplicate; 10]) {
        array_list::append(&mut e, list, key).unwrap();
    }
    let set = copy(&mut e, list).unwrap();
    let map = backing(&e, set).unwrap();
    assert_eq!(mutation::integer(&e, map, MAP, "threshold").unwrap(), 24);
    assert_eq!(mutation::integer(&e, map, MAP, "modCount").unwrap(), 3);
    assert_eq!(snapshot::elements(&e, set).unwrap(), [first, 0, second]);
    let separate = copy(&mut e, set).unwrap();
    assert_ne!(map, backing(&e, separate).unwrap());
    assert!(call(&mut e, set, INTERFACE, "remove", duplicate));
    assert!(call(&mut e, set, COLLECTION, "remove", 0));
    assert_eq!(snapshot::elements(&e, set).unwrap(), [second]);
    assert_eq!(
        snapshot::elements(&e, separate).unwrap(),
        [first, 0, second]
    );
}

#[test]
fn removal_preserves_both_bin_links_and_insertion_order() {
    let mut e = Engine::new().unwrap();
    let set = bootstrap::new_default(&mut e, SET, "Ljava/util/LinkedHashSet;").unwrap();
    let map = backing(&e, set).unwrap();
    let keys = ["AaAa", "AaBB", "BBAa", "BBBB"].map(|s| e.new_string(s).unwrap());
    for k in keys {
        assert!(call(&mut e, set, INTERFACE, "add", k));
    }
    let middle = e.new_string("AaBB").unwrap();
    assert!(call(&mut e, set, INTERFACE, "remove", middle));
    assert!(!call(&mut e, set, SET, "remove", middle));
    assert_eq!(mutation::integer(&e, map, MAP, "modCount").unwrap(), 5);
    for k in [keys[0], keys[2], keys[3]] {
        assert!(call(&mut e, set, INTERFACE, "contains", k));
    }
    assert!(call(&mut e, set, CLASS, "add", middle));
    assert_eq!(
        snapshot::elements(&e, set).unwrap(),
        [keys[0], keys[2], keys[3], middle]
    );
    for k in [keys[0], middle, keys[3], keys[2]] {
        assert!(call(&mut e, set, SET, "remove", k));
        assert!(!call(&mut e, set, SET, "contains", k));
    }
    assert_eq!(snapshot::elements(&e, set).unwrap(), [] as [u64; 0]);
    assert_eq!(mutation::integer(&e, map, MAP, "modCount").unwrap(), 10);
    assert!(call(&mut e, set, CLASS, "add", keys[1]));
    assert_eq!(snapshot::elements(&e, set).unwrap(), [keys[1]]);
}

#[test]
fn ordinary_set_removes_equal_keys_and_distinguishes_null_from_every_string() {
    let mut e = Engine::new().unwrap();
    let plain = bootstrap::new_default(&mut e, SET, "Ljava/util/HashSet;").unwrap();
    let payload = [u16::MAX, 0, 0, 0, 0];
    let key = crate::strings::create(&mut e, &payload).unwrap();
    let other = crate::strings::create(&mut e, &payload).unwrap();
    assert_ne!(key, other);
    assert!(call(&mut e, plain, INTERFACE, "add", key));
    assert!(call(&mut e, plain, COLLECTION, "add", 0));
    assert!(!call(&mut e, plain, INTERFACE, "add", other));
    let copy = copy(&mut e, plain).unwrap();
    assert!(call(&mut e, plain, INTERFACE, "remove", other));
    assert!(!call(&mut e, plain, INTERFACE, "remove", key));
    assert!(call(&mut e, plain, COLLECTION, "remove", 0));
    assert_eq!(snapshot::elements(&e, plain).unwrap(), [] as [u64; 0]);
    assert_eq!(snapshot::elements(&e, copy).unwrap(), [key, 0]);
}

#[test]
fn null_collection_throws_and_an_unmodeled_source_is_not_an_empty_set() {
    let mut e = Engine::new().unwrap();
    let Err(Error::UncaughtJavaException { object }) = copy(&mut e, 0) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    let obj = bootstrap::new_default(&mut e, SET, "Ljava/lang/Object;").unwrap();
    assert!(copy(&mut e, obj).is_err());
    let uninitialized = instances::allocate(&mut e, SET, "Ljava/util/HashSet;").unwrap();
    assert!(copy(&mut e, uninitialized).is_err());
}

#[test]
fn fixed_list_view_is_copied_once_and_empty_singletons_give_empty_sets() {
    use crate::java::{arrays, bytecode::cow};
    let mut e = Engine::new().unwrap();
    let array = arrays::allocate(&mut e, SET, "[Ljava/lang/String;", 3).unwrap();
    let element = e.new_string("original").unwrap();
    arrays::put_reference(&mut e, array, 0, element).unwrap();
    arrays::put_reference(&mut e, array, 2, element).unwrap();
    let owner = "java/util/Arrays";
    let method = cow::definitions(owner)
        .find(|m| m.name == "asList")
        .unwrap();
    let Some(Returned::Reference(view)) =
        cow::as_list::invoke(&mut e, owner, &method, &[Register::Reference(array)]).unwrap()
    else {
        panic!()
    };
    let id = copy(&mut e, view).unwrap();
    arrays::put_reference(&mut e, array, 0, 0).unwrap();
    assert_eq!(snapshot::elements(&e, id).unwrap(), [element, 0]);
    let id = copy(&mut e, view).unwrap();
    assert_eq!(snapshot::elements(&e, id).unwrap(), [0, element]);
    classes::initialize_engine(&mut e, "java/util/Collections", 1).unwrap();
    for (name, ty) in [
        ("EMPTY_LIST", "Ljava/util/List;"),
        ("EMPTY_SET", "Ljava/util/Set;"),
    ] {
        let Value::Reference(empty) =
            e.java_methods.classes["java/util/Collections"].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        let id = copy(&mut e, empty).unwrap();
        assert_eq!(snapshot::elements(&e, id).unwrap(), [] as [u64; 0]);
    }
}

#[test]
fn singleton_lists_are_collection_sources_even_when_the_element_is_null() {
    use crate::java::bytecode::{cow::singleton, file_jni_tests};
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let hash = bootstrap::new_default(&mut e, SET, "Ljava/util/HashSet;").unwrap();
    let class = e.intern_class(SET).unwrap();
    let add = file_jni_tests::method(&mut e, class, "addAll", "(Ljava/util/Collection;)Z");
    let item = e.new_string("only").unwrap();
    for element in [item, 0] {
        let Returned::Reference(source) =
            singleton::factory(&mut e, &[Register::Reference(element)]).unwrap()
        else {
            panic!()
        };
        let linked = copy(&mut e, source).unwrap();
        assert_eq!(snapshot::elements(&e, linked).unwrap(), [element]);
        for expected in [1, 0] {
            assert_eq!(
                file_jni_tests::call(&mut e, 37, &[hash, add, source]),
                expected
            );
        }
    }
    assert_eq!(snapshot::elements(&e, hash).unwrap(), [item, 0]);
}
