//! Managed invoke-virtual (35c) and invoke-virtual/range (3rc).
use super::*;
use crate::java::{
    classes::RuntimeClass,
    instances::{self, Construction},
};
use crate::Engine;
use droidvm_apk::dex::{Class, ExceptionTable, Handler, TryRange};

fn implementation(units: &[u16]) -> Method {
    let mut body = ordinary("(I)I", 3, 2, units);
    body.access_flags = 1; // public instance method, v1 = this, v2 = argument
    body
}

fn receiver(e: &mut Engine, override_body: Option<&[u16]>) -> u64 {
    named_receiver(e, "test/Child", override_body)
}

fn named_receiver(e: &mut Engine, child: &str, override_body: Option<&[u16]>) -> u64 {
    // Both implementations can read a string index absent in the caller.
    // The inherited method also requires an index absent in the subclass.
    for (name, parent, body, source) in [
        (
            "test/Class",
            "java/lang/Throwable",
            Some(implementation(&[0x001a, 7, 0x020f])), // return v2
            string_literal_source("classes2.dex", 7, b"base", 4),
        ),
        (
            child,
            "test/Class",
            override_body.map(implementation),
            string_literal_source("classes3.dex", 6, b"child", 5),
        ),
    ] {
        let mut class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: body.into_iter().collect(),
        })
        .unwrap();
        class.source = Some(Arc::new(source));
        e.java_methods.classes.insert(name.into(), class);
    }
    let id = instances::allocate(e, "Example", &format!("L{child};")).unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}

fn caller(ranged: bool, result: &str, after_invoke: &[u16]) -> Method {
    // Incoming words occupy the final two registers. The range form must
    // handle the first register beyond the 35c four-bit operand limit.
    let (registers, instruction, operands) = if ranged {
        (18, 0x0274, 16)
    } else {
        (3, 0x206e, 0x21)
    };
    let mut units = vec![instruction, 0, operands];
    units.extend_from_slice(after_invoke);
    let mut m = ordinary(&format!("(Ltest/Class;I){result}"), registers, 2, &units);
    m.code.as_mut().unwrap().outgoing = 2;
    m
}

#[test]
fn virtual_calls_select_the_override_or_inherited_body_and_return_its_argument_result() {
    let source = invocation_result_source("I", true);
    let input = 0xdead_beef_u32;
    // const-string v0, string@6; neg-int v0, v2; return v0
    let negate = [0x001a, 6, 0x207b, 0x000f];
    for (body, expected) in [
        (None, input),
        (Some(negate.as_slice()), input.wrapping_neg()),
    ] {
        let mut e = Engine::new().unwrap();
        let id = receiver(&mut e, body);
        let args = [Register::Reference(id), Register::Word(input)];
        for ranged in [false, true] {
            let m = caller(ranged, "I", &[0x000a, 0x000f]);
            let result = execute_static("Example", &m, Some(&source), &args, Some(&mut e)).unwrap();
            assert_eq!(result, Returned::Word(expected));
            assert_eq!(e.java_methods.execution_depth, 0);
        }
    }
}

#[test]
fn throwing_override_delivers_this_to_the_callers_invoke_handler() {
    let source = invocation_result_source("I", true);
    let mut e = Engine::new().unwrap();
    let id = receiver(&mut e, Some(&[0x0127])); // throw v1 (this)
    let args = [Register::Reference(id), Register::Word(42)];
    for ranged in [false, true] {
        // A normal return would yield null. Only the invoke is protected.
        let mut m = caller(
            ranged,
            "Ljava/lang/Throwable;",
            &[0x0012, 0x0011, 0x000d, 0x0011],
        );
        let code = m.code.as_mut().unwrap();
        code.tries = 1;
        code.exceptions = Some(ExceptionTable {
            ranges: vec![TryRange {
                start: 0,
                end: 3,
                handler: 0,
            }],
            handlers: vec![Handler {
                typed: vec![("Ljava/lang/Throwable;".into(), 5)],
                catch_all: None,
            }],
        });
        let result = execute_static("Example", &m, Some(&source), &args, Some(&mut e)).unwrap();
        assert_eq!(result, Returned::Reference(id));
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(crate::jni::pending(&e), None);
    }
}

fn flags(e: &mut Engine, class: &str, flags: u32) {
    let runtime = e.java_methods.classes.get_mut(class).unwrap();
    Arc::get_mut(&mut runtime.definition).unwrap().methods[0].access_flags = flags;
}

#[test]
fn package_access_and_private_shadowing_preserve_the_resolved_slot() {
    let source = invocation_result_source("I", true);
    let call = caller(false, "I", &[0x000a, 0x000f]);
    for (base, child, expected) in [(0, 1, 9), (1, 2, 9), (1, 1, 5)] {
        let mut e = Engine::new().unwrap();
        let id = named_receiver(&mut e, "other/Child", Some(&[0x5012, 0x000f]));
        flags(&mut e, "test/Class", base);
        flags(&mut e, "other/Child", child);
        let args = [Register::Reference(id), Register::Word(9)];
        let result =
            execute_static("test/Peer", &call, Some(&source), &args, Some(&mut e)).unwrap();
        assert_eq!(result, Returned::Word(expected));
        if base == 0 {
            assert!(
                execute_static("other/Peer", &call, Some(&source), &args, Some(&mut e)).is_err()
            );
        }
        assert_eq!(e.java_methods.frames, Vec::new());
        assert!(e.java_methods.ids.is_empty());
    }
}

#[test]
fn invalid_virtual_targets_and_incomplete_receivers_do_not_execute_either_body() {
    let source = invocation_result_source("I", true);
    let call = caller(true, "I", &[0x000a, 0x000f]);
    for (base, child, construction) in [
        (0x11, 1, Construction::Complete),  // final method
        (2, 1, Construction::Complete),     // private reference
        (9, 1, Construction::Complete),     // static reference
        (1, 9, Construction::Complete),     // static override
        (1, 0x401, Construction::Complete), // abstract target
        (1, 1, Construction::Allocated),
        (1, 1, Construction::Running(u32::MAX)),
    ] {
        let mut e = Engine::new().unwrap();
        let id = receiver(&mut e, Some(&[0x5012, 0x000f]));
        flags(&mut e, "test/Class", base);
        flags(&mut e, "test/Child", child);
        e.java_instances.values.get_mut(&id).unwrap().construction = construction;
        let args = [Register::Reference(id), Register::Word(9)];
        assert!(execute_static("Example", &call, Some(&source), &args, Some(&mut e)).is_err());
        assert_eq!(e.java_methods.execution_steps, 1);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(crate::jni::pending(&e), None);
    }
}

fn int_method_id(e: &mut Engine, owner: &str) -> u64 {
    let key = crate::java::Key {
        class: owner.into(),
        name: "method".into(),
        descriptor: "(I)I".into(),
        is_static: false,
    };
    crate::java::method_ids::intern(e, &key).unwrap()
}

// A single jint in a jvalue union is also the stack argument of a
// stack-only AAPCS64 va_list. Only its low 32 bits are significant.
fn int_arguments(e: &mut Engine) -> [u64; 3] {
    let input = 0x1234_5678_dead_beef_u64;
    let value = e.alloc_data(8, 8).unwrap();
    e.write_u64(value, input).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, value).unwrap();
    [input, list, value]
}

#[test]
fn jni_int_calls_use_the_override_for_a_base_method_id_and_preserve_thrown_objects() {
    use crate::{jni, RegisterARM64};

    // The superclass returns its int unchanged. The child negates it or throws this.
    for (body, throws) in [(&[0x207b, 0x000f][..], false), (&[0x0127][..], true)] {
        let mut e = Engine::new().unwrap();
        let object = receiver(&mut e, Some(body));
        let id = int_method_id(&mut e, "test/Class");
        let [input, list, value] = int_arguments(&mut e);
        for (slot, arg) in [(49, input), (50, list), (51, value)] {
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            e.uc.reg_write(RegisterARM64::X2, id).unwrap();
            e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
            e.set_ret(u64::MAX).unwrap();

            // CallLongMethod, V and A must reject an int ID before dispatch.
            let steps = e.java_methods.execution_steps;
            assert!(matches!(
                jni::call(&mut e, slot + 3),
                Err(Error::InvalidJavaMethod(_))
            ));
            assert_eq!(e.java_methods.execution_steps, steps);
            assert_eq!(e.reg(0).unwrap(), u64::MAX);
            assert_eq!(jni::pending(&e), None);

            jni::call(&mut e, slot).unwrap();
            if throws {
                assert_eq!(e.reg(0).unwrap(), 0);
                assert_eq!(jni::pending(&e), Some(object));
                jni::call(&mut e, 17).unwrap();
            } else {
                assert_eq!(e.reg(0).unwrap(), u64::from((input as u32).wrapping_neg()));
            }
            assert_eq!(jni::pending(&e), None);
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
        assert_eq!(e.read_u64(list).unwrap(), value);
        assert_eq!(e.read_u64(value).unwrap(), input);
    }
}

#[test]
fn jni_nonvirtual_int_calls_execute_the_declared_body_on_the_same_child_receiver() {
    use crate::{jni, RegisterARM64};

    let mut e = Engine::new().unwrap();
    let object = receiver(&mut e, Some(&[0x207b, 0x000f])); // child negates v2
    let base = e.intern_class("test/Class").unwrap();
    let child = e.intern_class("test/Child").unwrap();
    let unrelated = e.intern_class("java/lang/String").unwrap();
    let base_id = int_method_id(&mut e, "test/Class");
    let child_id = int_method_id(&mut e, "test/Child");
    let [input, list, value] = int_arguments(&mut e);
    let word = input as u32;

    for (slot, arg) in [(79, input), (80, list), (81, value)] {
        for (mirror, id, expected) in [
            (base, base_id, Some(word)),
            (child, child_id, Some(word.wrapping_neg())),
            (base, child_id, None),
            (child, base_id, None),
            (unrelated, base_id, None),
        ] {
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            e.uc.reg_write(RegisterARM64::X2, mirror).unwrap();
            e.uc.reg_write(RegisterARM64::X3, id).unwrap();
            e.uc.reg_write(RegisterARM64::X4, arg).unwrap();
            e.set_ret(u64::MAX).unwrap();
            e.java_methods.execution_steps = 0;
            let result = jni::call(&mut e, slot);
            if let Some(expected) = expected {
                result.unwrap();
                assert_eq!(e.reg(0).unwrap(), u64::from(expected));
            } else {
                assert!(result.is_err());
                assert_eq!(e.java_methods.execution_steps, 0);
                assert_eq!(e.reg(0).unwrap(), u64::MAX);
            }
            assert_eq!(jni::pending(&e), None);
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }
    assert_eq!(e.read_u64(list).unwrap(), value);
    assert_eq!(e.read_u64(value).unwrap(), input);
}

#[test]
fn nonvirtual_handles_preserve_inherited_ids_and_thrown_identity() {
    use crate::{jni, RegisterARM64};
    for throws in [false, true] {
        let mut e = Engine::new().unwrap();
        jni::install_jvm(&mut e).unwrap();
        let (env, _) = jni::install_env(&mut e).unwrap();
        let object = receiver(&mut e, throws.then_some(&[0x0127][..]));
        let child = e.intern_class("test/Child").unwrap();
        let id = int_method_id(&mut e, if throws { "test/Child" } else { "test/Class" });
        let mut handle = |slot, raw| {
            e.set_ret(env).unwrap();
            e.uc.reg_write(RegisterARM64::X1, raw).unwrap();
            jni::call(&mut e, slot).unwrap();
            let h = e.reg(0).unwrap();
            assert_ne!(h, raw);
            h
        };
        let local = handle(25, object);
        let global = handle(21, child);
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, local).unwrap();
        e.uc.reg_write(RegisterARM64::X2, global).unwrap();
        e.uc.reg_write(RegisterARM64::X3, id).unwrap();
        e.uc.reg_write(RegisterARM64::X4, 42).unwrap();
        jni::call(&mut e, 79).unwrap();
        assert_eq!(e.reg(0).unwrap(), if throws { 0 } else { 42 });
        assert_eq!(jni::pending(&e), throws.then_some(object));
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

fn call_super(e: &mut Engine, class: &str, object: u64, ranged: bool) -> Result<Returned, Error> {
    let source = invocation_result_source("I", true);
    let mut body = caller(ranged, "I", &[0x000a, 0x000f]);
    body.name = "callSuper".into();
    body.access_flags = 1;
    body.descriptor = "(I)I".into();
    // invoke-super {v1, v2} or invoke-super/range {v16 .. v17}, method@0
    body.code.as_mut().unwrap().units[0] = if ranged { 0x0275 } else { 0x206f };
    let entry = prepare_frame(
        Cow::Borrowed(class),
        MethodRef::Borrowed(&body),
        Some(SourceRef::Borrowed(&source)),
        &[Register::Reference(object), Register::Word(11)],
        Some(e),
        false,
    )?;
    execute_entry(entry, Some(e))
}

#[test]
fn invoke_super_starts_at_the_callers_parent_even_for_a_grandparent_reference() {
    let mut e = Engine::new().unwrap();
    let child = receiver(&mut e, Some(&[0x207b, 0x000f])); // Child negates its input.
    let mut grandchild = RuntimeClass::new(Class {
        name: "Ltest/Grandchild;".into(),
        parent: Some("Ltest/Child;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![implementation(&[0x5012, 0x000f])], // virtual call would return 5
    })
    .unwrap();
    grandchild.source = Some(Arc::new(string_literal_source(
        "classes4.dex",
        4,
        b"leaf",
        4,
    )));
    e.java_methods
        .classes
        .insert("test/Grandchild".into(), grandchild);
    let leaf = instances::allocate(&mut e, "Example", "Ltest/Grandchild;").unwrap();
    e.java_instances.values.get_mut(&leaf).unwrap().construction = Construction::Complete;

    for ranged in [false, true] {
        // Each instruction names test/Class.method(I)I. The superclass of
        // the calling class determines where method selection starts.
        for (class, object, expected) in [
            ("test/Child", child, 11),
            ("test/Child", leaf, 11),
            ("test/Grandchild", leaf, 11_u32.wrapping_neg()),
        ] {
            let result = call_super(&mut e, class, object, ranged).unwrap();
            assert_eq!(result, Returned::Word(expected));
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }
}

#[test]
fn invoke_super_rejects_a_non_ancestor_owner_and_a_static_declaration_before_dispatch() {
    for ranged in [false, true] {
        let mut e = Engine::new().unwrap();
        let child = receiver(&mut e, Some(&[0x5012, 0x000f]));
        for (class, access) in [("test/Class", 1), ("test/Child", 9)] {
            flags(&mut e, "test/Class", access);
            assert!(call_super(&mut e, class, child, ranged).is_err());
            assert_eq!(e.java_methods.execution_steps, 1);
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
            assert_eq!(crate::jni::pending(&e), None);
        }
    }
}

#[test]
fn nonvirtual_private_method_id_requires_the_declaring_mirror_even_without_a_child_method() {
    use crate::{jni, RegisterARM64};

    // A child declaration with the same signature has its own method identity.
    for child_body in [Some(&[0x207b, 0x000f][..]), None] {
        let mut e = Engine::new().unwrap();
        let object = receiver(&mut e, child_body);
        flags(&mut e, "test/Class", 2); // ACC_PRIVATE
        let id = int_method_id(&mut e, "test/Class");
        let base = e.intern_class("test/Class").unwrap();
        let child = e.intern_class("test/Child").unwrap();
        let [input, list, value] = int_arguments(&mut e);
        for (slot, arg) in [(79, input), (80, list), (81, value)] {
            for mirror in [child, base] {
                e.uc.reg_write(RegisterARM64::X1, object).unwrap();
                e.uc.reg_write(RegisterARM64::X2, mirror).unwrap();
                e.uc.reg_write(RegisterARM64::X3, id).unwrap();
                e.uc.reg_write(RegisterARM64::X4, arg).unwrap();
                e.set_ret(u64::MAX).unwrap();
                e.java_methods.execution_steps = 0;

                let result = jni::call(&mut e, slot);
                if mirror == child {
                    assert!(result.is_err());
                    assert_eq!(e.java_methods.execution_steps, 0);
                    assert_eq!(e.reg(0).unwrap(), u64::MAX);
                } else {
                    result.unwrap();
                    assert_eq!(e.reg(0).unwrap(), u64::from(input as u32));
                }
                assert_eq!(jni::pending(&e), None);
                assert_eq!(e.java_methods.execution_depth, 0);
                assert_eq!(e.java_methods.frames, Vec::new());
            }
        }
    }
}

#[test]
fn instance_callback_replaces_only_the_body_on_an_unconstructed_receiver() {
    use crate::{java::HostCallbackResult, jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    let object = receiver(&mut e, None);
    let id = int_method_id(&mut e, "test/Class");
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Allocated;
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    assert!(jni::call(&mut e, 49).is_err());
    e.register_instance_callback("test/Class", "method", "(I)I", HostCallbackResult::Int(-19))
        .unwrap();
    let args = int_arguments(&mut e);
    for (slot, arg) in (49..=51).zip(args) {
        e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
        jni::call(&mut e, slot).unwrap();
        assert_eq!(e.reg(0).unwrap(), u64::from((-19_i32) as u32));
        assert!(
            jni::call(&mut e, slot + 3).is_err(),
            "accepted int ID in a long slot"
        );
    }
    e.uc.reg_write(RegisterARM64::X3, 0).unwrap();
    assert!(jni::call(&mut e, 51).is_err(), "null jvalue array");
    assert_eq!(
        e.java_instances.values[&object].construction,
        Construction::Allocated
    );
}

#[test]
fn instance_callback_rejects_wrong_receiver_and_nonvirtual_mirror() {
    use crate::{java::HostCallbackResult, jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    let object = receiver(&mut e, None);
    let id = int_method_id(&mut e, "test/Class");
    let unrelated = e.new_string("other").unwrap();
    e.register_instance_callback("test/Class", "method", "(I)I", HostCallbackResult::Int(19))
        .unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    for bad in [0, unrelated, u64::MAX] {
        e.uc.reg_write(RegisterARM64::X1, bad).unwrap();
        assert!(jni::call(&mut e, 49).is_err(), "accepted receiver {bad}");
    }
    e.uc.reg_write(RegisterARM64::X1, object).unwrap();
    e.uc.reg_write(RegisterARM64::X3, id).unwrap();
    for name in ["test/Class", "test/Child", "java/lang/String"] {
        let class = e.intern_class(name).unwrap();
        e.uc.reg_write(RegisterARM64::X2, class).unwrap();
        assert_eq!(jni::call(&mut e, 79).is_ok(), name != "java/lang/String");
    }
}

#[test]
fn jni_virtual_entry_only_accepts_explicit_host_allocations_without_completing_them() {
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    receiver(&mut e, Some(&[0x207b, 0x000f]));
    let method = int_method_id(&mut e, "test/Class");
    let source = invocation_result_source("I", true);
    let invoke = caller(false, "I", &[0x000a, 0x000f]);
    for object in [
        e.allocate_native_receiver("test/Child").unwrap(),
        e.allocate_native_argument("test/Child", true).unwrap(),
    ] {
        e.uc.reg_write(RegisterARM64::X1, object).unwrap();
        e.uc.reg_write(RegisterARM64::X2, method).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 42).unwrap();
        jni::call(&mut e, 49).unwrap();
        assert_eq!(e.reg(0).unwrap() as u32, (-42_i32) as u32);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Allocated
        );
        let args = [Register::Reference(object), Register::Word(42)];
        assert!(execute_static("Example", &invoke, Some(&source), &args, Some(&mut e)).is_err());
        for state in [Construction::Running(99), Construction::Failed] {
            e.java_instances
                .values
                .get_mut(&object)
                .unwrap()
                .construction = state;
            assert!(jni::call(&mut e, 49).is_err());
        }
    }
}
