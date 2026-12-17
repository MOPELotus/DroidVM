//! Inherited JNI lookups through a hash-bound, two-class synthetic DEX.
use super::*;
use crate::{java::classes::State, jni};

const CHILD: &str = "test/Child";

// Relocate an ID table without changing the indices in the original fixture.
pub(super) fn extend_table(bytes: &mut Vec<u8>, header: usize, width: usize, rows: &[u8]) {
    let read = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let count = read(header);
    let old = read(header + 4);
    align(bytes);
    let table = bytes.len() as u32;
    bytes.extend_from_within(old..old + count * width);
    bytes.extend_from_slice(rows);
    let new_count = (count + rows.len() / width) as u32;
    bytes[header..header + 4].copy_from_slice(&new_count.to_le_bytes());
    bytes[header + 4..header + 8].copy_from_slice(&table.to_le_bytes());
}

fn hierarchy(e: &mut Engine, is_static: bool, overrides: bool) -> tempfile::TempDir {
    let mut bytes = dex("method", if is_static { 9 } else { 1 }, &[]);
    let mut strings = Vec::new();
    for text in ["Ltest/Child;", "<clinit>"] {
        strings.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
    }
    extend_table(&mut bytes, 56, 4, &strings);
    extend_table(&mut bytes, 64, 4, &4_u32.to_le_bytes()); // type@3 = Child
    let mut methods = vec![3, 0, 0, 0, 5, 0, 0, 0]; // method@1 = Child.<clinit>()V
    if overrides {
        methods.extend_from_slice(&[3, 0, 0, 0, 3, 0, 0, 0]); // method@2 = Child.method()V
    }
    extend_table(&mut bytes, 88, 8, &methods);
    let code = bytes.len() as u32;
    // Distinguish the two-instruction initializer from the parent's return-void.
    for unit in [1_u16, 0, 0, 0, 0, 0, 2, 0, 0x0012, 0x000e] {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let data = bytes.len() as u32;
    bytes.extend([0, 0, 1, u8::from(overrides), 1]);
    bytes.extend(leb(0x10008));
    bytes.extend(leb(code));
    if overrides {
        assert!(!is_static);
        bytes.extend([2, 1]);
        bytes.extend(leb(512)); // Same return-void body as the parent instance method.
    }
    let child = [3, 1, 0, 0, u32::MAX, 0, data, 0]; // superclass type@0 = test/Class
    extend_table(&mut bytes, 96, 32, &child.map(u32::to_le_bytes).concat());
    let size = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&size.to_le_bytes());
    anchor(e, &bytes)
}

pub(super) fn child_query(e: &mut Engine, is_static: bool) -> u64 {
    setup(e, "method", "()V");
    let child = e.intern_class(CHILD).unwrap();
    e.uc.reg_write(RegisterARM64::X1, child).unwrap();
    e.set_ret(u64::MAX).unwrap();
    jni::call(e, if is_static { 113 } else { 33 }).unwrap();
    e.reg(0).unwrap()
}

#[test]
fn inherited_method_ids_belong_to_the_parent_but_lookup_initializes_the_child_once() {
    for is_static in [false, true] {
        let mut e = Engine::new().unwrap();
        let _apk = hierarchy(&mut e, is_static, false);
        let parent = query(&mut e, "method", is_static).unwrap();
        assert_ne!(parent, 0);
        crate::java::archive::ensure_loaded(&mut e, CHILD).unwrap();
        assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
        e.java_methods.execution_steps = 0;
        assert_eq!(child_query(&mut e, is_static), parent);
        assert_eq!(e.java_methods.classes[CHILD].state, State::Initialized);
        assert_eq!(e.java_methods.execution_steps, 2);
        e.java_methods.execution_steps = 0;
        assert_eq!(child_query(&mut e, is_static), parent);
        assert_eq!(e.java_methods.execution_steps, 0);
        assert_eq!(e.java_methods.ids.len(), 1);
        assert_eq!(jni::pending(&e), None);

        if is_static {
            let child = e.intern_class(CHILD).unwrap();
            e.uc.reg_write(RegisterARM64::X1, child).unwrap();
            e.uc.reg_write(RegisterARM64::X2, parent).unwrap();
            jni::call(&mut e, 141).unwrap(); // CallStaticVoidMethod
            assert_eq!(e.java_methods.execution_steps, 1);
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn overridden_method_id_is_distinct_and_stable_when_looked_up_child_first() {
    let mut e = Engine::new().unwrap();
    let _apk = hierarchy(&mut e, false, true);
    let child = child_query(&mut e, false);
    let parent = query(&mut e, "method", false).unwrap();
    assert_ne!(child, 0);
    assert_ne!(parent, 0);
    assert_ne!(child, parent);
    assert_eq!(child_query(&mut e, false), child);
    assert_eq!(e.java_methods.ids.len(), 2);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn inherited_staticness_mismatch_raises_no_such_method_without_publishing_an_id() {
    for is_static in [false, true] {
        let mut e = Engine::new().unwrap();
        let _apk = hierarchy(&mut e, is_static, false);
        assert_eq!(child_query(&mut e, !is_static), 0);
        let error = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&error].class,
            "java/lang/NoSuchMethodError"
        );
        assert_eq!(e.java_methods.classes[CHILD].state, State::Initialized);
        assert!(e.java_methods.ids.is_empty());
        jni::call(&mut e, 17).unwrap();
        let id = child_query(&mut e, is_static);
        assert_ne!(id, 0);
        assert_eq!(query(&mut e, "method", is_static).unwrap(), id);
        assert_eq!(e.java_methods.ids.len(), 1);
        assert_eq!(jni::pending(&e), None);
    }
}
