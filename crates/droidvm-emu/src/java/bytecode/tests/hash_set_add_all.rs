//! DEX and JNI `addAll` must publish changes on the same `HashSet`.
use super::super::file_jni_tests::{call, method as lookup};
use super::*;
use crate::java::bootstrap;
use crate::{jni, Engine};

#[test]
fn hash_set_add_all_from_dex_and_jni_tracks_changes_and_nulls() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class("java/util/HashSet").unwrap();
    let [dest, src] = [(); 2].map(|()| {
        bootstrap::new_default(&mut e, "java/lang/Object", "Ljava/util/HashSet;").unwrap()
    });
    let add = lookup(&mut e, class, "add", "(Ljava/lang/Object;)Z");
    let size = lookup(&mut e, class, "size", "()I");
    let add_all = lookup(&mut e, class, "addAll", "(Ljava/util/Collection;)Z");
    for set in [dest, src] {
        let value = e.new_string("same").unwrap();
        assert_eq!(call(&mut e, 37, &[set, add, value]), 1);
    }
    assert_eq!(call(&mut e, 37, &[dest, add_all, src]), 0);
    assert_eq!(call(&mut e, 37, &[src, add, 0]), 1);
    for (owner, opcode, operands, expected) in [
        ("Ljava/util/Set;", 0x2072, 0x0010, 1),
        ("Ljava/util/HashSet;", 0x0274, 0, 0),
    ] {
        let source = bootstrap_method_source(owner, "addAll", "Z", "ZL");
        let mut m = ordinary(
            "(Ljava/util/HashSet;Ljava/util/Collection;)Z",
            2,
            2,
            &[opcode, 0, operands, 0x000a, 0x000f],
        );
        m.code.as_mut().unwrap().outgoing = 2;
        let args = [Register::Reference(dest), Register::Reference(src)];
        assert_eq!(
            execute_static("Example", &m, Some(&source), &args, Some(&mut e)).unwrap(),
            Returned::Word(expected)
        );
    }
    assert_eq!(call(&mut e, 49, &[dest, size]), 2);
    assert_eq!(call(&mut e, 37, &[dest, add_all, dest]), 0);
    let value = e.new_string("third").unwrap();
    assert_eq!(call(&mut e, 37, &[src, add, value]), 1);
    assert_eq!(call(&mut e, 37, &[dest, add_all, src]), 1);
    assert_eq!(call(&mut e, 49, &[dest, size]), 3);
    call(&mut e, 37, &[dest, add_all, 0]);
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&thrown].class,
        "java/lang/NullPointerException"
    );
}
