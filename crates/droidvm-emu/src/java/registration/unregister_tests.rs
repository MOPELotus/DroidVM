//! Android 16 ART `UnregisterNatives`, `jni_internal.cc` lines 2720–2741.
use crate::java::{
    classes::{RuntimeClass, State},
    constructors::throwable,
    Key,
};
use crate::{jni, Engine, Error, RegisterARM64};
use droidvm_apk::dex::{Class, Method};

const PARENT: &str = "test/Native";
const CHILD: &str = "test/Child";
const EMPTY: &str = "test/Empty";

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    super::install_test_class(&mut e);
    let overloads = [("(I)V", 0x101), ("(J)V", 0x109)]
        .into_iter()
        .map(|(descriptor, access_flags)| Method {
            name: "test".into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
        .collect::<Vec<_>>();
    for (name, methods) in [(CHILD, overloads), (EMPTY, vec![])] {
        let class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{PARENT};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods,
        })
        .unwrap();
        e.java_methods.classes.insert(name.into(), class);
    }
    e
}

fn register(e: &mut Engine, descriptor: &str) -> u64 {
    let child = e.intern_class(CHILD).unwrap();
    let function = e.words_stub(&[0xd65f_03c0]).unwrap();
    let text = format!("test\0{descriptor}\0");
    let start = e.alloc_data(text.len() as u64, 8).unwrap();
    e.write(start, text.as_bytes()).unwrap();
    let table = e.alloc_data(24, 8).unwrap();
    e.write_u64(table, start).unwrap();
    e.write_u64(table + 8, start + 5).unwrap();
    e.write_u64(table + 16, function).unwrap();
    e.uc.reg_write(RegisterARM64::X1, child).unwrap();
    e.uc.reg_write(RegisterARM64::X2, table).unwrap();
    e.uc.reg_write(RegisterARM64::X3, 1).unwrap();
    jni::call(e, 215).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(jni::pending(e), None);
    function
}

fn unregister(e: &mut Engine, class: u64) -> Result<u64, Error> {
    e.set_ret(u64::MAX)?;
    e.uc.reg_write(RegisterARM64::X1, class)?;
    jni::call(e, 216)?;
    e.reg(0)
}

fn key(owner: &str, descriptor: &str, is_static: bool) -> Key {
    Key {
        class: owner.into(),
        name: "test".into(),
        descriptor: descriptor.into(),
        is_static,
    }
}

#[test]
fn unregister_removes_all_declared_overloads_but_keeps_the_inherited_binding() {
    let mut e = fixture();
    let child = e.intern_class(CHILD).unwrap();
    let parent = e.intern_class(PARENT).unwrap();
    let inherited = register(&mut e, "()V");
    register(&mut e, "(I)V");
    register(&mut e, "(J)V");
    let history = e.registry.0.clone();
    assert_eq!(e.java_methods.bindings.len(), 3);
    assert_eq!(unregister(&mut e, child).unwrap(), 0);
    assert_eq!(e.java_methods.bindings.len(), 1);
    assert_eq!(
        e.java_methods.bindings[&key(PARENT, "()V", false)],
        inherited
    );
    assert_eq!(unregister(&mut e, parent).unwrap(), 0);
    assert!(e.java_methods.bindings.is_empty());
    assert_eq!(e.registry.0, history);
    for owner in [PARENT, CHILD] {
        assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
    }
    assert!(e.java_methods.ids.is_empty());
}

#[test]
fn repeated_unregistration_and_empty_subclasses_leave_other_bindings_intact() {
    let mut e = fixture();
    let empty = e.intern_class(EMPTY).unwrap();
    let parent = e.intern_class(PARENT).unwrap();
    let inherited = register(&mut e, "()V");
    let local = register(&mut e, "(J)V");
    let history = e.registry.0.clone();
    for class in [empty, empty, parent, parent] {
        assert_eq!(unregister(&mut e, class).unwrap(), 0);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(e.java_methods.bindings[&key(CHILD, "(J)V", true)], local);
        if class == empty {
            assert_eq!(
                e.java_methods.bindings[&key(PARENT, "()V", false)],
                inherited
            );
        } else {
            assert_eq!(e.java_methods.bindings.len(), 1);
        }
    }
    assert_eq!(e.java_methods.classes[EMPTY].state, State::Uninitialized);
    assert_eq!(e.registry.0, history);
}

#[test]
fn registration_after_removal_binds_the_new_entry_without_rewriting_history() {
    let mut e = fixture();
    let child = e.intern_class(CHILD).unwrap();
    let original = register(&mut e, "(I)V");
    assert_eq!(unregister(&mut e, child).unwrap(), 0);
    assert!(e.java_methods.bindings.is_empty());
    let replacement = register(&mut e, "(I)V");
    assert_ne!(original, replacement);
    assert_eq!(e.java_methods.bindings.len(), 1);
    assert_eq!(
        e.java_methods.bindings[&key(CHILD, "(I)V", false)],
        replacement
    );
    assert_eq!(e.registry.0.len(), 2);
    assert_eq!(e.registry.0[0].site, e.locate(original));
    assert_eq!(e.registry.0[1].site, e.locate(replacement));
}

#[test]
fn null_and_non_class_references_cannot_unregister_methods() {
    let mut e = fixture();
    register(&mut e, "(I)V");
    let before = e.java_methods.bindings.clone();
    let history = e.registry.0.clone();
    assert!(matches!(unregister(&mut e, 0), Err(Error::GuestAbort(_))));
    let text = e.new_string(CHILD).unwrap();
    let raw = e.new_object(0).unwrap();
    for id in [text, raw, u64::MAX] {
        assert!(matches!(
            unregister(&mut e, id),
            Err(Error::InvalidJavaObject(_))
        ));
    }
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.java_methods.bindings, before);
    assert_eq!(e.registry.0, history);
}

#[test]
fn pending_exception_blocks_removal_until_the_caller_clears_it() {
    let mut e = fixture();
    let child = e.intern_class(CHILD).unwrap();
    let function = register(&mut e, "(J)V");
    let exception = throwable::no_such_method(&mut e, "pending").unwrap();
    jni::raise(&mut e, exception).unwrap();
    assert!(matches!(
        unregister(&mut e, child),
        Err(Error::JniContext(_))
    ));
    assert_eq!(jni::pending(&e), Some(exception));
    assert_eq!(e.java_methods.bindings[&key(CHILD, "(J)V", true)], function);
    jni::call(&mut e, 17).unwrap();
    assert_eq!(unregister(&mut e, child).unwrap(), 0);
    assert!(e.java_methods.bindings.is_empty());
    assert_eq!(e.registry.0.len(), 1);
}
