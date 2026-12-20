//! Managed interface dispatch through both DEX invocation formats.
use super::*;
use crate::java::{
    classes::RuntimeClass,
    instances::{self, Construction},
};
use crate::Engine;
use droidvm_apk::dex::Class;

const ROOT: &str = "test/Class";
const OBJECT: &str = "java/lang/Object";
const BASE: &str = "test/Base";
const IMPL: &str = "test/Impl";
const LEFT: &str = "test/Left";
const RIGHT: &str = "test/Right";

fn body(delta: u16) -> Method {
    // Only the callee DEX has string@6. Return the incoming v2 plus a
    // distinct literal to identify which implementation actually ran.
    let mut m = ordinary("(I)I", 3, 2, &[0x001a, 6, 0x00d8, (delta << 8) | 2, 0x000f]);
    m.access_flags = 1;
    m
}

fn abstract_method() -> Method {
    Method {
        name: "method".into(),
        descriptor: "(I)I".into(),
        access_flags: 0x401,
        code: None,
    }
}

// None denotes an interface, whose DEX superclass is always Object.
fn install(
    e: &mut Engine,
    name: &str,
    superclass: Option<&str>,
    interfaces: &[&str],
    method: Option<Method>,
) {
    let parent = superclass.unwrap_or(OBJECT);
    let mut class = RuntimeClass::new(Class {
        name: format!("L{name};"),
        parent: Some(format!("L{parent};")),
        interfaces: interfaces.iter().map(|n| format!("L{n};")).collect(),
        access_flags: if superclass.is_some() { 1 } else { 0x601 },
        static_values_offset: 0,
        fields: vec![],
        methods: method.into_iter().collect(),
    })
    .unwrap();
    class.source = Some(Arc::new(string_literal_source(
        "classes2.dex",
        6,
        name.as_bytes(),
        name.len() as u8,
    )));
    e.java_methods.classes.insert(name.into(), class);
}

fn check_dispatch(e: &mut Engine, expected: Option<u32>) {
    let object = instances::allocate(e, "test/Caller", "Ltest/Impl;").unwrap();
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Complete;
    let source = invocation_result_source("I", true);
    let args = [Register::Reference(object), Register::Word(40)];
    for (registers, opcode, operands) in [(3, 0x2072, 0x21), (18, 0x0278, 16)] {
        // Object admits the unrelated receiver into the caller frame so
        // rejection must happen at the actual invoke-interface instruction.
        let mut caller = ordinary(
            "(Ljava/lang/Object;I)I",
            registers,
            2,
            &[opcode, 0, operands, 0x000a, 0x000f],
        );
        caller.code.as_mut().unwrap().outgoing = 2;
        let result = execute_static("test/Caller", &caller, Some(&source), &args, Some(e));
        if let Some(word) = expected {
            assert_eq!(result.unwrap(), Returned::Word(word));
        } else {
            assert!(result.is_err());
            assert_eq!(e.java_methods.execution_steps, 1);
        }
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(crate::jni::pending(e), None);
    }
}

#[test]
fn public_receiver_and_inherited_methods_take_precedence_over_defaults() {
    for (implementation, expected) in [(Some(body(3)), 43), (None, 42)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, BASE, Some(OBJECT), &[], Some(body(2)));
        install(&mut e, IMPL, Some(BASE), &[ROOT], implementation);
        check_dispatch(&mut e, Some(expected));
    }
}

#[test]
fn matching_class_method_requires_actual_interface_membership() {
    for implements in [false, true] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(abstract_method()));
        let inherited = [ROOT];
        let interfaces = if implements { &inherited[..] } else { &[] };
        install(&mut e, BASE, Some(OBJECT), interfaces, None);
        install(&mut e, IMPL, Some(BASE), &[], Some(body(2)));
        check_dispatch(&mut e, implements.then_some(42));
    }
}

#[test]
fn subinterface_override_or_abstract_redeclaration_masks_the_ancestor_default() {
    for (declaration, expected) in [
        (None, Some(41)),
        (Some(body(2)), Some(42)),
        (Some(abstract_method()), None),
    ] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, LEFT, None, &[ROOT], declaration);
        install(&mut e, IMPL, Some(OBJECT), &[LEFT], None);
        check_dispatch(&mut e, expected);
    }
}

#[test]
fn diamond_inherits_one_default_and_a_more_specific_branch_wins() {
    for (declaration, expected) in [(None, 41), (Some(body(2)), 42)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, LEFT, None, &[ROOT], declaration);
        install(&mut e, RIGHT, None, &[ROOT], None);
        install(&mut e, IMPL, Some(OBJECT), &[RIGHT, LEFT], None);
        check_dispatch(&mut e, Some(expected));
    }
}

#[test]
fn unrelated_defaults_conflict_in_either_declaration_order() {
    for interfaces in [[ROOT, RIGHT], [RIGHT, ROOT]] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, RIGHT, None, &[], Some(body(2)));
        install(&mut e, IMPL, Some(OBJECT), &interfaces, None);
        check_dispatch(&mut e, None);
    }
}

#[test]
fn symbolic_interface_must_declare_or_inherit_a_virtual_method() {
    for (declaration, expected) in [(None, Some(43)), (Some(9), None), (Some(2), None)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, LEFT, None, &[], Some(body(3)));
        let method = declaration.map(|flags| {
            let mut m = body(1);
            m.access_flags = flags;
            m
        });
        install(&mut e, ROOT, None, &[LEFT], method);
        install(&mut e, IMPL, Some(OBJECT), &[ROOT], None);
        check_dispatch(&mut e, expected);
    }
    let mut e = Engine::new().unwrap();
    install(&mut e, ROOT, None, &[], None);
    install(&mut e, IMPL, Some(OBJECT), &[ROOT], Some(body(2)));
    check_dispatch(&mut e, None);
}

#[test]
fn abstract_redeclaration_suppresses_a_default_across_an_empty_intermediate_interface() {
    let mut e = Engine::new().unwrap();
    install(&mut e, ROOT, None, &[], Some(body(1)));
    install(&mut e, LEFT, None, &[ROOT], None);
    install(&mut e, RIGHT, None, &[LEFT], Some(abstract_method()));
    install(&mut e, IMPL, Some(OBJECT), &[ROOT, RIGHT], None);
    check_dispatch(&mut e, None);
}

fn check_interface_super(e: &mut Engine, expected: Option<u32>) {
    let object = instances::allocate(e, IMPL, "Ltest/Impl;").unwrap();
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Complete;
    let source = invocation_result_source("I", true);
    let args = [Register::Reference(object), Register::Word(40)];
    for (registers, opcode, operands) in [(3, 0x206f, 0x21), (18, 0x0275, 16)] {
        let mut caller = ordinary("(I)I", registers, 2, &[opcode, 0, operands, 0x000a, 0x000f]);
        caller.name = "callInterfaceSuper".into();
        caller.access_flags = 1;
        caller.code.as_mut().unwrap().outgoing = 2;
        let frame = prepare_frame(
            Cow::Borrowed(IMPL),
            MethodRef::Borrowed(&caller),
            Some(SourceRef::Borrowed(&source)),
            &args,
            Some(e),
            false,
        )
        .unwrap();
        let result = execute_entry(frame, Some(e));
        if let Some(word) = expected {
            assert_eq!(result.unwrap(), Returned::Word(word));
        } else {
            assert!(result.is_err());
            assert_eq!(e.java_methods.execution_steps, 1);
        }
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(crate::jni::pending(e), None);
    }
}

#[test]
fn interface_super_uses_only_the_named_direct_interface_and_its_ancestors() {
    for (declaration, expected) in [(Some(body(1)), 41), (None, 42)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, LEFT, None, &[], Some(body(2)));
        install(&mut e, ROOT, None, &[LEFT], declaration);
        install(&mut e, RIGHT, None, &[], Some(body(3)));
        install(&mut e, IMPL, Some(OBJECT), &[RIGHT, ROOT], Some(body(4)));
        // Ordinary interface dispatch returns 44. Explicit ROOT.super
        // must bypass both that override and the sibling default (43).
        check_dispatch(&mut e, Some(44));
        check_interface_super(&mut e, Some(expected));
    }
}

#[test]
fn interface_super_rejects_indirect_owners_and_abstract_redeclarations() {
    let mut indirect = Engine::new().unwrap();
    install(&mut indirect, ROOT, None, &[], Some(body(1)));
    install(&mut indirect, LEFT, None, &[ROOT], None);
    install(&mut indirect, IMPL, Some(OBJECT), &[LEFT], Some(body(4)));
    check_interface_super(&mut indirect, None);

    let mut masked = Engine::new().unwrap();
    install(&mut masked, LEFT, None, &[], Some(body(2)));
    install(&mut masked, ROOT, None, &[LEFT], Some(abstract_method()));
    install(&mut masked, IMPL, Some(OBJECT), &[ROOT], Some(body(4)));
    check_interface_super(&mut masked, None);
}

#[test]
fn jni_interface_method_id_selects_virtual_and_nonvirtual_bodies_in_all_argument_forms() {
    use crate::java::{method_ids, Key};
    use crate::{jni, RegisterARM64};
    for (implementation, expected) in [(None, 41), (Some(body(2)), 42)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, IMPL, Some(OBJECT), &[ROOT], implementation);
        let object = instances::allocate(&mut e, IMPL, "Ltest/Impl;").unwrap();
        e.java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Complete;
        let key = Key {
            class: ROOT.into(),
            name: "method".into(),
            descriptor: "(I)I".into(),
            is_static: false,
        };
        let id = method_ids::intern(&mut e, &key).unwrap();
        let arg = e.alloc_data(8, 8).unwrap();
        e.write_u64(arg, 40).unwrap();
        let list = e.alloc_data(32, 16).unwrap();
        e.write(list, &[0; 32]).unwrap();
        e.write_u64(list, arg).unwrap();
        let mirror = e.intern_class(ROOT).unwrap();
        for (slot, value) in [(49, 40), (50, list), (51, arg)] {
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            e.uc.reg_write(RegisterARM64::X2, id).unwrap();
            e.uc.reg_write(RegisterARM64::X3, value).unwrap();
            jni::call(&mut e, slot).unwrap();
            assert_eq!(e.reg(0).unwrap(), expected);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(e.java_methods.frames, Vec::new());
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            e.uc.reg_write(RegisterARM64::X2, mirror).unwrap();
            e.uc.reg_write(RegisterARM64::X3, id).unwrap();
            e.uc.reg_write(RegisterARM64::X4, value).unwrap();
            jni::call(&mut e, slot + 30).unwrap();
            assert_eq!(e.reg(0).unwrap(), 41);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }
}

#[test]
fn nonvirtual_interface_requires_a_matching_receiver_mirror_and_default() {
    use crate::java::linking::{virtual_method, Dispatch};
    use droidvm_apk::dex::MemberReference;
    for (method, interfaces, mirror) in [
        (abstract_method(), vec![ROOT], ROOT),
        (body(1), vec![], ROOT),
        (body(1), vec![ROOT], IMPL),
    ] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(method));
        install(&mut e, IMPL, Some(OBJECT), &interfaces, Some(body(2)));
        let object = instances::allocate(&mut e, IMPL, "Ltest/Impl;").unwrap();
        e.java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Complete;
        let mirror = e.intern_class(mirror).unwrap();
        let target = MemberReference {
            owner: format!("L{ROOT};"),
            name: "method".into(),
            descriptor: "(I)I".into(),
        };
        assert!(matches!(
            virtual_method(&mut e, ROOT, &target, object, Dispatch::Nonvirtual(mirror)),
            Err(crate::Error::InvalidJavaMethod(_))
        ));
    }
}

#[test]
fn text_utils_invokes_the_actual_char_sequence_length_or_propagates_its_exception() {
    for (units, expected) in [
        ([0x0012, 0x000f], Some(1)),
        ([0x2012, 0x000f], Some(0)),
        ([0x0012, 0x0027], None),
    ] {
        let mut e = Engine::new().unwrap();
        let mut length = ordinary("()I", 2, 1, &units);
        length.access_flags = 1;
        length.name = "length".into();
        install(
            &mut e,
            IMPL,
            Some(OBJECT),
            &["java/lang/CharSequence"],
            Some(length),
        );
        let object = instances::allocate(&mut e, IMPL, "Ltest/Impl;").unwrap();
        e.java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Complete;
        let source = bootstrap_method_source("Landroid/text/TextUtils;", "isEmpty", "Z", "ZL");
        for opcode in [0x1071, 0x0177] {
            let mut caller = ordinary(
                "(Ljava/lang/CharSequence;)Z",
                1,
                1,
                &[opcode, 0, 0, 0x000a, 0x000f],
            );
            caller.code.as_mut().unwrap().outgoing = 1;
            let result = execute_static(
                OBJECT,
                &caller,
                Some(&source),
                &[Register::Reference(object)],
                Some(&mut e),
            );
            if let Some(value) = expected {
                assert_eq!(result.unwrap(), Returned::Word(value));
            } else {
                let Err(Error::UncaughtJavaException { object: exception }) = result else {
                    panic!("unexpected length result {result:?}")
                };
                assert_eq!(
                    e.java_instances.values[&exception].class,
                    "java/lang/NullPointerException"
                );
            }
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }
}

#[test]
fn char_sequence_length_dispatches_to_strings_builders_and_dex() {
    let mut e = Engine::new().unwrap();
    let mut length = ordinary("()I", 2, 1, &[0x5012, 0x000f]);
    length.access_flags = 1;
    length.name = "length".into();
    install(
        &mut e,
        IMPL,
        Some(OBJECT),
        &["java/lang/CharSequence"],
        Some(length),
    );
    let object = instances::allocate(&mut e, IMPL, "Ltest/Impl;").unwrap();
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Complete;
    let text = e.new_string("a😀").unwrap();
    let builder = crate::java::bootstrap::new_default(
        &mut e,
        "java/lang/StringBuilder",
        "Ljava/lang/StringBuilder;",
    )
    .unwrap();
    let src = bootstrap_method_source("Ljava/lang/CharSequence;", "length", "I", "I");
    for opcode in [0x1072, 0x0178] {
        let mut caller = ordinary(
            "(Ljava/lang/CharSequence;)I",
            1,
            1,
            &[opcode, 0, 0, 0x000a, 0x000f],
        );
        caller.code.as_mut().unwrap().outgoing = 1;
        let mut run = |id| {
            execute_static(
                OBJECT,
                &caller,
                Some(&src),
                &[Register::Reference(id)],
                Some(&mut e),
            )
        };
        for (id, n) in [(text, 3), (builder, 0), (object, 5)] {
            assert_eq!(run(id).unwrap(), Returned::Word(n));
        }
        assert!(matches!(run(0), Err(Error::UncaughtJavaException { .. })));
    }
}

#[test]
fn char_sequence_char_at_uses_utf16_code_units_and_signed_bounds() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("a😀").unwrap();
    let src = bootstrap_method_source("Ljava/lang/CharSequence;", "charAt", "C", "CI");
    for (opcode, operand) in [(0x2072, 0x10), (0x0278, 0)] {
        let mut caller = ordinary(
            "(Ljava/lang/CharSequence;I)C",
            2,
            2,
            &[opcode, 0, operand, 0x000a, 0x000f],
        );
        caller.code.as_mut().unwrap().outgoing = 2;
        let run = |e: &mut Engine, n| {
            execute_static(
                OBJECT,
                &caller,
                Some(&src),
                &[Register::Reference(text), Register::Word(n)],
                Some(e),
            )
        };
        for (n, unit) in "a😀".encode_utf16().enumerate() {
            assert_eq!(
                run(&mut e, n as u32).unwrap(),
                Returned::Word(u32::from(unit))
            );
        }
        for n in [-1_i32, 3] {
            let Err(Error::UncaughtJavaException { object }) = run(&mut e, n as u32) else {
                panic!()
            };
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, "java/lang/StringIndexOutOfBoundsException");
            let crate::java::values::Value::Reference(label) = instance.fields[&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!()
            };
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, label).unwrap()).unwrap(),
                format!("length=3; index={n}")
            );
        }
    }
}

#[test]
fn string_subsequences_follow_utf16_boundaries_and_copy_proper_slices() {
    let mut e = Engine::new().unwrap();
    let text = e.new_string("a😀").unwrap();
    for (owner, name, result, opcode, regs) in [
        (
            "Ljava/lang/CharSequence;",
            "subSequence",
            "Ljava/lang/CharSequence;",
            0x0378,
            0,
        ),
        (
            "Ljava/lang/String;",
            "subSequence",
            "Ljava/lang/CharSequence;",
            0x306e,
            0x210,
        ),
        (
            "Ljava/lang/String;",
            "substring",
            "Ljava/lang/String;",
            0x0374,
            0,
        ),
    ] {
        let src = bootstrap_method_source(owner, name, result, "LII");
        let mut m = ordinary(
            &format!("({owner}II){result}"),
            3,
            3,
            &[opcode, 0, regs, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 3;
        let run = |e: &mut Engine, a, b| {
            execute_static(
                OBJECT,
                &m,
                Some(&src),
                &[
                    Register::Reference(text),
                    Register::Word(a),
                    Register::Word(b),
                ],
                Some(e),
            )
        };
        assert_eq!(run(&mut e, 0, 3).unwrap(), Returned::Reference(text));
        let Returned::Reference(part) = run(&mut e, 1, 2).unwrap() else {
            panic!()
        };
        assert_eq!(&*crate::strings::contents(&e, part).unwrap(), &[0xd83d]);
        let Returned::Reference(empty) = run(&mut e, 3, 3).unwrap() else {
            panic!()
        };
        assert!(crate::strings::contents(&e, empty).unwrap().is_empty());
        assert_ne!(run(&mut e, 3, 3).unwrap(), Returned::Reference(empty));
        for (a, b) in [(u32::MAX, 0), (2, 1), (0, 4)] {
            let Err(Error::UncaughtJavaException { object }) = run(&mut e, a, b) else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/StringIndexOutOfBoundsException"
            );
        }
    }
}

#[test]
fn unmodifiable_map_factory_shares_backing_and_reuses_an_exact_view() {
    use crate::java::{bootstrap::new_default, values::Value};
    let mut e = Engine::new().unwrap();
    let map = new_default(
        &mut e,
        "java/util/LinkedHashMap",
        "Ljava/util/LinkedHashMap;",
    )
    .unwrap();
    let src = bootstrap_method_source(
        "Ljava/util/Collections;",
        "unmodifiableMap",
        "Ljava/util/Map;",
        "LL",
    );
    for opcode in [0x1071, 0x0177] {
        let mut m = ordinary(
            "(Ljava/util/Map;)Ljava/util/Map;",
            1,
            1,
            &[opcode, 0, 0, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        let run = |e: &mut Engine, receiver| {
            execute_static(
                OBJECT,
                &m,
                Some(&src),
                &[Register::Reference(receiver)],
                Some(e),
            )
        };
        let Returned::Reference(view) = run(&mut e, map).unwrap() else {
            panic!()
        };
        let obj = &e.java_instances.values[&view];
        assert_eq!(obj.class, "java/util/Collections$UnmodifiableMap");
        assert_eq!(obj.construction, Construction::Complete);
        assert_eq!(
            obj.fields[&(obj.class.clone(), "m".into(), "Ljava/util/Map;".into())],
            Value::Reference(map)
        );
        assert_eq!(run(&mut e, view).unwrap(), Returned::Reference(view));
        assert_ne!(run(&mut e, map).unwrap(), Returned::Reference(view));
        let Err(Error::UncaughtJavaException { object }) = run(&mut e, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
    }
}

#[test]
fn dex_trim_only_strips_outer_units_through_space_and_preserves_raw_surrogates() {
    let mut e = Engine::new().unwrap();
    let ty = "Ljava/lang/String;";
    let src = bootstrap_method_source(ty, "trim", ty, "L");
    let unchanged = e.new_utf16_string(&[0x21, 0x20, 0x2003]).unwrap();
    let empty = e.new_string("").unwrap();
    let inner = [0xd800, 0, 0x20, 0xdc00, 0xa0];
    let mut padded: Vec<u16> = (0..=0x20).collect();
    padded.extend(inner);
    padded.extend(0..=0x20);
    let input = e.new_utf16_string(&padded).unwrap();
    for opcode in [0x106e, 0x0174] {
        let mut m = ordinary(
            &format!("({ty}){ty}"),
            1,
            1,
            &[opcode, 0, 0, 0x000c, 0x0011],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        let run = |e: &mut Engine, id| {
            execute_static(OBJECT, &m, Some(&src), &[Register::Reference(id)], Some(e)).unwrap()
        };
        for id in [unchanged, empty] {
            assert_eq!(run(&mut e, id), Returned::Reference(id));
        }
        let Returned::Reference(output) = run(&mut e, input) else {
            panic!()
        };
        assert_eq!(&*crate::strings::contents(&e, output).unwrap(), &inner);
        assert_ne!(run(&mut e, input), Returned::Reference(output));
        assert_eq!(&*crate::strings::contents(&e, input).unwrap(), &padded);
    }
}

#[test]
fn jni_trim_preserves_an_empty_receiver_but_allocates_each_empty_slice() {
    use crate::java::bytecode::file_jni_tests::{call, method, string};
    let mut e = Engine::new().unwrap();
    crate::jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let trim = method(&mut e, class, "trim", "()Ljava/lang/String;");
    let blank = e.new_string("\0\t\r\n ").unwrap();
    let empty = e.intern_utf16_string(&[]).unwrap();
    for slot in 34..=36 {
        let same = call(&mut e, slot, &[empty, trim, 0]);
        assert_eq!(call(&mut e, 24, &[same, empty]), 1);
        let a = call(&mut e, slot, &[blank, trim, 0]);
        let b = call(&mut e, slot, &[blank, trim, 0]);
        assert_eq!(string(&mut e, a), "");
        assert_eq!(call(&mut e, 24, &[a, b]), 0);
        assert_eq!(call(&mut e, 24, &[a, empty]), 0);
        assert_eq!(crate::jni::pending(&e), None);
    }
}

#[test]
fn instance_callback_answers_an_opaque_native_interface_only_when_registered() {
    use crate::java::{method_ids, HostCallbackResult, Key};
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    install(&mut e, ROOT, None, &[], Some(abstract_method()));
    let receiver = e.allocate_native_argument(ROOT, true).unwrap();
    let mut key = Key {
        class: ROOT.into(),
        name: "method".into(),
        descriptor: "(I)I".into(),
        is_static: false,
    };
    let id = method_ids::intern(&mut e, &key).unwrap();
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    assert!(matches!(
        jni::call(&mut e, 49),
        Err(crate::Error::JavaLinkingUnavailable(message))
            if message == "unregistered instance callback: Ltest/Class;->method(I)I"
    ));
    e.register_static_callback(ROOT, "method", "(I)I", HostCallbackResult::Int(44))
        .unwrap();
    assert!(jni::call(&mut e, 49).is_err());
    e.register_instance_callback(ROOT, "method", "(I)I", HostCallbackResult::Int(17))
        .unwrap();
    assert!(e
        .register_instance_callback(ROOT, "method", "(I)I", HostCallbackResult::Int(20))
        .is_err());
    jni::call(&mut e, 49).unwrap();
    assert_eq!(e.reg(0).unwrap(), 17);
    key.is_static = true;
    let wrong = method_ids::intern(&mut e, &key).unwrap();
    e.uc.reg_write(RegisterARM64::X2, wrong).unwrap();
    assert!(jni::call(&mut e, 49).is_err());
}

#[test]
fn host_interface_handle_respects_inherited_defaults_and_abstract_redeclarations() {
    use crate::java::{method_ids, Key};
    use crate::{jni, RegisterARM64};
    for (declaration, answer) in [
        (None, Some(41)),
        (Some(body(2)), Some(42)),
        (Some(abstract_method()), None),
    ] {
        let mut e = Engine::new().unwrap();
        install(&mut e, ROOT, None, &[], Some(body(1)));
        install(&mut e, LEFT, None, &[ROOT], declaration);
        let receiver = e.allocate_native_argument(LEFT, true).unwrap();
        let key = Key {
            class: ROOT.into(),
            name: "method".into(),
            descriptor: "(I)I".into(),
            is_static: false,
        };
        let id = method_ids::intern(&mut e, &key).unwrap();
        for (reg, value) in [
            (RegisterARM64::X1, receiver),
            (RegisterARM64::X2, id),
            (RegisterARM64::X3, 40),
        ] {
            e.uc.reg_write(reg, value).unwrap();
        }
        let result = jni::call(&mut e, 49);
        if let Some(expected) = answer {
            result.unwrap();
            assert_eq!(e.reg(0).unwrap(), expected);
        } else {
            assert!(matches!(result,
                Err(crate::Error::JavaLinkingUnavailable(message))
                    if message == "unregistered instance callback: Ltest/Class;->method(I)I"));
        }
        assert_eq!(
            e.java_instances.values[&receiver].construction,
            Construction::Allocated
        );
    }
}

fn callback_reference(is_static: bool) {
    use crate::java::{arrays, method_ids, HostCallbackResult, Key};
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    let text = e.new_string("ok").unwrap();
    let bytes = e.new_byte_array(&[1, 2]).unwrap();
    let strings = arrays::allocate(&mut e, ROOT, "[Ljava/lang/String;", 0).unwrap();
    let mirror = e.intern_class("java/lang/String").unwrap();
    let register = if is_static {
        Engine::register_static_callback
    } else {
        Engine::register_instance_callback
    };
    for (index, (result, id, valid)) in [
        ("Ljava/lang/String;", mirror, false),
        ("[I", bytes, false),
        ("[Ljava/lang/Object;", bytes, false),
        ("[B", text, false),
        ("Ljava/lang/String;", text, true),
        ("Ljava/lang/Object;", bytes, true),
        ("[Ljava/lang/Object;", strings, true),
        ("[B", bytes, true),
        ("Ljava/lang/Class;", mirror, true),
        ("Ltest/Later;", 0, true),
    ]
    .into_iter()
    .enumerate()
    {
        let owner = format!("test/Answer{index}");
        let descriptor = format!("(){result}");
        register(
            &mut e,
            &owner,
            "method",
            &descriptor,
            HostCallbackResult::Reference(id),
        )
        .unwrap();
        let mut method = ordinary(&descriptor, 1, u16::from(!is_static), &[0x0012, 0x0011]);
        method.access_flags = if is_static { 9 } else { 1 };
        install(&mut e, &owner, Some(OBJECT), &[], Some(method));
        let key = Key {
            class: owner.clone(),
            name: "method".into(),
            descriptor,
            is_static,
        };
        let method_id = method_ids::intern(&mut e, &key).unwrap();
        let receiver = if is_static {
            e.intern_class(&owner).unwrap()
        } else {
            e.allocate_native_argument(&owner, false).unwrap()
        };
        e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
        e.uc.reg_write(RegisterARM64::X2, method_id).unwrap();
        e.set_ret(u64::MAX).unwrap();
        let outcome = jni::call(&mut e, if is_static { 114 } else { 34 });
        if valid {
            outcome.unwrap();
            assert_eq!(e.reg(0).unwrap(), id);
        } else {
            assert!(
                matches!(outcome, Err(Error::InvalidJavaMethod(_))),
                "{result}: {outcome:?}"
            );
            assert_eq!(e.reg(0).unwrap(), u64::MAX);
        }
        assert!(jni::pending(&e).is_none());
    }
}
#[test]
fn static_callback_reference_must_match_object_or_array_at_publication() {
    callback_reference(true);
}
#[test]
fn instance_callback_reference_must_match_object_or_array_at_publication() {
    callback_reference(false);
}
