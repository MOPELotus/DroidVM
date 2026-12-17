//! Both DEX call forms reference `Ltest/Class;->method(I)I`.
use super::*;
use crate::java::classes::{RuntimeClass, State};
use crate::Engine;
use droidvm_apk::dex::Class;

const BASE: &str = "test/Base";
const CHILD: &str = "test/Class";

fn hierarchy(child_method: Option<Method>) -> Engine {
    let mut e = Engine::new().unwrap();
    // Only the base DEX has string@7. Its static method loads that constant
    // and returns the incoming word from v1.
    let base_method = ordinary("(I)I", 2, 1, &[0x001a, 7, 0x010f]);
    for (owner, parent, body, source) in [
        (
            BASE,
            "java/lang/Object",
            Some(base_method),
            string_literal_source("classes2.dex", 7, b"base", 4),
        ),
        (
            CHILD,
            BASE,
            child_method,
            string_literal_source("classes3.dex", 6, b"child", 5),
        ),
    ] {
        let mut class = RuntimeClass::new(Class {
            name: format!("L{owner};"),
            parent: Some(format!("L{parent};")),
            access_flags: 1,
            interfaces: vec![],
            static_values_offset: 0,
            fields: vec![],
            methods: body.into_iter().collect(),
        })
        .unwrap();
        class.source = Some(Arc::new(source));
        e.java_methods.classes.insert(owner.into(), class);
    }
    e
}

fn invoke(e: &mut Engine, ranged: bool) -> Result<Returned, Error> {
    let source = invocation_result_source("I", true);
    let (instruction, argument) = if ranged { (0x0177, 16) } else { (0x1071, 1) };
    let mut caller = ordinary(
        "(I)I",
        argument + 1,
        1,
        &[instruction, 0, argument, 0x000a, 0x000f],
    );
    caller.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "test/Caller",
        &caller,
        Some(&source),
        &[Register::Word(23)],
        Some(e),
    )
}

#[test]
fn inherited_static_call_uses_the_base_dex_and_only_initializes_the_declarer() {
    for ranged in [false, true] {
        let mut e = hierarchy(None);
        assert_eq!(invoke(&mut e, ranged).unwrap(), Returned::Word(23));
        assert_eq!(e.java_methods.classes[BASE].state, State::Initialized);
        assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
        assert!(!e.java_methods.classes[CHILD].static_values_applied);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

#[test]
fn hiding_static_declaration_takes_precedence_and_initializes_the_child() {
    for ranged in [false, true] {
        let negate = ordinary("(I)I", 1, 1, &[0x007b, 0x000f]);
        let mut e = hierarchy(Some(negate));
        assert_eq!(
            invoke(&mut e, ranged).unwrap(),
            Returned::Word(23_u32.wrapping_neg())
        );
        assert_eq!(e.java_methods.classes[BASE].state, State::Initialized);
        assert_eq!(e.java_methods.classes[CHILD].state, State::Initialized);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

#[test]
fn matching_child_instance_method_blocks_static_fallback_before_initialization() {
    for ranged in [false, true] {
        let mut instance = ordinary("(I)I", 2, 2, &[0x010f]);
        instance.access_flags = 1;
        let mut e = hierarchy(Some(instance));
        assert!(invoke(&mut e, ranged).is_err());
        for class in [BASE, CHILD] {
            assert_eq!(e.java_methods.classes[class].state, State::Uninitialized);
        }
        assert_eq!(e.java_methods.execution_steps, 1);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

#[test]
fn interface_static_call_initializes_only_the_declaring_interface_and_is_not_inherited() {
    for ranged in [false, true] {
        for declared in [false, true] {
            let mut e = hierarchy(declared.then(|| ordinary("(I)I", 1, 1, &[0x007b, 0x000f])));
            for name in [BASE, CHILD] {
                let class = e.java_methods.classes.get_mut(name).unwrap();
                let definition = Arc::get_mut(&mut class.definition).unwrap();
                definition.access_flags = 0x601;
                definition.parent = Some("Ljava/lang/Object;".into());
                if name == CHILD {
                    definition.interfaces.push(format!("L{BASE};"));
                }
            }
            let result = invoke(&mut e, ranged);
            if declared {
                assert_eq!(result.unwrap(), Returned::Word(23_u32.wrapping_neg()));
                assert_eq!(e.java_methods.classes[CHILD].state, State::Initialized);
            } else {
                assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
                assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
            }
            assert_eq!(e.java_methods.classes[BASE].state, State::Uninitialized);
            assert_eq!(
                e.java_methods.classes["java/lang/Object"].state,
                State::Uninitialized
            );
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }
}
