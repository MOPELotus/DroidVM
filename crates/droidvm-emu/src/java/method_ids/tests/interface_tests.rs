//! JNI interface lookup and initialization through two synthetic DEX interfaces.
use super::inherited_tests::{child_query, extend_table};
use super::*;
use crate::{java::classes::State, jni};

const PARENT: &str = "test/Class";
const CHILD: &str = "test/Child";
const PUBLIC_INTERFACE: u32 = 0x601;
const ABSTRACT: u32 = 0x401;
const DEFAULT: u32 = 1;
const STATIC: u32 = 9;

fn interfaces(e: &mut Engine, flags: u32) -> tempfile::TempDir {
    let mut bytes = dex("method", flags, &[]);
    bytes[164..168].copy_from_slice(&PUBLIC_INTERFACE.to_le_bytes());
    let child_name = bytes.len() as u32;
    bytes.extend_from_slice(b"\x0cLtest/Child;\0");
    extend_table(&mut bytes, 56, 4, &child_name.to_le_bytes());
    extend_table(&mut bytes, 64, 4, &4_u32.to_le_bytes()); // type@3 = Child
    let parents = bytes.len() as u32;
    bytes.extend([1, 0, 0, 0, 0, 0]); // one superinterface, type@0 = Class
    let child = [3, PUBLIC_INTERFACE, 1, parents, u32::MAX, 0, 0, 0];
    extend_table(&mut bytes, 96, 32, &child.map(u32::to_le_bytes).concat());
    let size = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&size.to_le_bytes());
    anchor(e, &bytes)
}

#[test]
fn interface_ids_are_stable_and_reject_the_wrong_staticness() {
    for flags in [ABSTRACT, DEFAULT, STATIC] {
        let mut e = Engine::new().unwrap();
        let _apk = interfaces(&mut e, flags);
        let is_static = flags == STATIC;
        let id = query(&mut e, "method", is_static).unwrap();
        assert_ne!(id, 0);
        assert_eq!(e.java_methods.classes[PARENT].state, State::Initialized);
        assert_missing(&mut e, "method", !is_static);
        assert_eq!(query(&mut e, "method", is_static).unwrap(), id);
        assert_eq!(e.java_methods.ids.len(), 1);
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn call_static_void_method_executes_the_declaring_interface_body() {
    let mut e = Engine::new().unwrap();
    let _apk = interfaces(&mut e, STATIC);
    let id = query(&mut e, "method", true).unwrap();
    assert_ne!(id, 0);
    let parent = e.intern_class(PARENT).unwrap();
    e.uc.reg_write(RegisterARM64::X1, parent).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    e.java_methods.execution_steps = 0;
    jni::call(&mut e, 141).unwrap();
    assert_eq!(e.java_methods.execution_steps, 1);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn inherited_interface_method_ids_initialize_only_the_queried_interface() {
    for flags in [ABSTRACT, DEFAULT] {
        let mut e = Engine::new().unwrap();
        let _apk = interfaces(&mut e, flags);
        let id = child_query(&mut e, false);
        assert_ne!(id, 0);
        assert_eq!(child_query(&mut e, false), id);
        assert_eq!(e.java_methods.classes[CHILD].state, State::Initialized);
        assert_eq!(e.java_methods.classes[PARENT].state, State::Uninitialized);
        assert_eq!(query(&mut e, "method", false).unwrap(), id);
        assert_eq!(e.java_methods.classes[PARENT].state, State::Initialized);
        assert_eq!(e.java_methods.ids.len(), 1);
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn static_interface_methods_are_not_inherited_even_after_id_publication() {
    let mut e = Engine::new().unwrap();
    let _apk = interfaces(&mut e, STATIC);
    for count in [0, 1] {
        assert_eq!(child_query(&mut e, true), 0);
        let error = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&error].class,
            "java/lang/NoSuchMethodError"
        );
        assert_eq!(e.java_methods.ids.len(), count);
        jni::call(&mut e, 17).unwrap();
        assert_ne!(query(&mut e, "method", true).unwrap(), 0);
        assert_eq!(jni::pending(&e), None);
    }
}
