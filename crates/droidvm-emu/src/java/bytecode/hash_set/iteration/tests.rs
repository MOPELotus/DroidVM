use super::*;
use crate::java::{bootstrap, bytecode::hash_set::invoke_call};

const SET_API: &str = "java/util/Set";
const ITER: &str = "java/util/Iterator";

fn call(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    item: Option<u64>,
) -> Result<Returned, Error> {
    let descriptor = match name {
        "iterator" => "()Ljava/util/Iterator;",
        "next" => "()Ljava/lang/Object;",
        "hasNext" => "()Z",
        "clear" => "()V",
        _ => "(Ljava/lang/Object;)Z",
    };
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let arg = item.map(Register::Reference);
    let interface = matches!(
        owner,
        "java/lang/Iterable" | "java/util/Collection" | SET_API | ITER
    );
    invoke_call(e, "test/Caller", &target, id, arg.as_slice(), interface)?.ok_or_else(invalid)
}

fn set(e: &mut Engine, owner: &str) -> u64 {
    bootstrap::new_default(e, SET, &format!("L{owner};")).unwrap()
}
fn iter(e: &mut Engine, id: u64, owner: &str) -> u64 {
    let Returned::Reference(it) = call(e, id, owner, "iterator", None).unwrap() else {
        panic!()
    };
    it
}
fn add(e: &mut Engine, id: u64, key: u64) -> Returned {
    call(e, id, SET_API, "add", Some(key)).unwrap()
}
fn next(e: &mut Engine, id: u64) -> Returned {
    call(e, id, ITER, "next", None).unwrap()
}
fn has(e: &mut Engine, id: u64) -> Returned {
    call(e, id, ITER, "hasNext", None).unwrap()
}
fn throws(e: &mut Engine, id: u64, expected: &str) {
    let Err(Error::UncaughtJavaException { object }) = call(e, id, ITER, "next", None) else {
        panic!()
    };
    assert_eq!(e.java_instances.values[&object].class, expected);
}

#[test]
fn iterators_use_real_interfaces_and_keep_independent_cursors() {
    let mut e = Engine::new().unwrap();
    for class in [SET, linked::CLASS] {
        let id = set(&mut e, class);
        let empty = iter(&mut e, id, SET_API);
        assert_eq!(has(&mut e, empty), Returned::Word(0));
        throws(&mut e, empty, "java/util/NoSuchElementException");
        let a = e.new_string("first").unwrap();
        let b = e.new_string("second").unwrap();
        assert_eq!(add(&mut e, id, a), Returned::Word(1));
        assert_eq!(has(&mut e, empty), Returned::Word(0));
        throws(&mut e, empty, "java/util/ConcurrentModificationException");
        assert_eq!(add(&mut e, id, b), Returned::Word(1));
        let keep = iter(&mut e, id, "java/lang/Iterable");
        for owner in [SET_API, "java/util/Collection", SET, class] {
            let it = iter(&mut e, id, owner);
            assert_ne!(it, keep);
            let equal = e.new_string("first").unwrap();
            assert_eq!(add(&mut e, id, equal), Returned::Word(0));
            assert_eq!(has(&mut e, it), Returned::Word(1));
            assert_eq!(has(&mut e, it), Returned::Word(1));
            assert_eq!(next(&mut e, it), Returned::Reference(a));
            assert_eq!(next(&mut e, it), Returned::Reference(b));
            assert_eq!(has(&mut e, it), Returned::Word(0));
            throws(&mut e, it, "java/util/NoSuchElementException");
        }
        assert_eq!(next(&mut e, keep), Returned::Reference(a));
        let c = e.new_string("third").unwrap();
        add(&mut e, id, c);
        assert_eq!(has(&mut e, keep), Returned::Word(1));
        throws(&mut e, keep, "java/util/ConcurrentModificationException");
    }
}
#[test]
fn equal_size_changes_invalidate_but_missed_removals_do_not() {
    let mut e = Engine::new().unwrap();
    let id = set(&mut e, SET);
    let item = e.new_string("x").unwrap();
    let other = e.new_string("y").unwrap();
    add(&mut e, id, item);
    let it = iter(&mut e, id, SET);
    assert_eq!(
        call(&mut e, id, SET, "remove", Some(other)).unwrap(),
        Returned::Word(0)
    );
    assert_eq!(next(&mut e, it), Returned::Reference(item));
    let it = iter(&mut e, id, SET);
    assert_eq!(
        call(&mut e, id, SET, "remove", Some(item)).unwrap(),
        Returned::Word(1)
    );
    add(&mut e, id, item);
    throws(&mut e, it, "java/util/ConcurrentModificationException");
    call(&mut e, id, SET, "clear", None).unwrap();
    let it = iter(&mut e, id, SET);
    call(&mut e, id, SET, "clear", None).unwrap();
    throws(&mut e, it, "java/util/ConcurrentModificationException");
}
#[test]
fn linked_iteration_follows_entries_across_resize_and_returns_null_keys() {
    let mut e = Engine::new().unwrap();
    let id = set(&mut e, linked::CLASS);
    let mut keys = vec![0];
    for i in 0..34 {
        keys.push(e.new_string(&format!("key{i}")).unwrap());
    }
    for &key in &keys {
        assert_eq!(add(&mut e, id, key), Returned::Word(1));
    }
    let it = iter(&mut e, id, "java/lang/Iterable");
    assert_eq!(e.java_instances.values[&it].class, LINKED_KEY);
    for key in keys {
        assert_eq!(has(&mut e, it), Returned::Word(1));
        assert_eq!(next(&mut e, it), Returned::Reference(key));
    }
    assert_eq!(has(&mut e, it), Returned::Word(0));
}
