//! Synthetic DEX control flow. No exception or method comes from the APK.
use super::*;
use crate::java::{
    classes::RuntimeClass,
    instances::{Construction, Instance},
};
use crate::Engine;
use droidvm_apk::dex::{Class, ExceptionTable, Handler, TryRange};

const EX: &str = "test/Problem";

fn throwable(engine: &mut Engine) -> u64 {
    let definition = Class {
        name: format!("L{EX};"),
        parent: Some("Ljava/lang/Throwable;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![],
    };
    engine
        .java_methods
        .classes
        .insert(EX.into(), RuntimeClass::new(definition).unwrap());
    let object = engine.new_object(0).unwrap();
    engine.java_instances.values.insert(
        object,
        Instance {
            class: EX.into(),
            construction: Construction::Complete,
            host_native_handle: false,
            finalizer: None,
            identity_hash: None,
            constructed_owners: std::collections::HashSet::new(),
            fields: std::collections::HashMap::new(),
        },
    );
    object
}

fn protect(method: &mut Method, end: u32, typed: &[(&str, u32)], catch_all: Option<u32>) {
    let code = method.code.as_mut().unwrap();
    code.tries = 1;
    code.exceptions = Some(ExceptionTable {
        ranges: vec![TryRange {
            start: 0,
            end,
            handler: 0,
        }],
        handlers: vec![Handler {
            typed: typed
                .iter()
                .map(|(name, pc)| (format!("L{name};"), *pc))
                .collect(),
            catch_all,
        }],
    });
}

#[test]
fn matching_handler_receives_the_original_object_before_later_catches() {
    let mut engine = Engine::new().unwrap();
    let value = throwable(&mut engine);
    let mut body = ordinary(
        "(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
        2,
        1,
        &[0x0127, 0x000d, 0x0011, 0x0012, 0x0011],
    );
    protect(
        &mut body,
        1,
        &[("test/Missing", 3), ("java/lang/Throwable", 1), (EX, 3)],
        Some(3),
    );
    let result = execute_static(
        "Example",
        &body,
        None,
        &[Register::Reference(value)],
        Some(&mut engine),
    )
    .unwrap();
    assert_eq!(result, Returned::Reference(value));
    assert_eq!(engine.java_methods.execution_steps, 3);
}

#[test]
fn typed_miss_uses_catch_all_and_nonthrowing_path_skips_handlers() {
    let mut engine = Engine::new().unwrap();
    let value = throwable(&mut engine);
    let mut body = ordinary(
        "(Ljava/lang/Throwable;)I",
        2,
        1,
        &[0x0127, 0x1012, 0x000f, 0x2012, 0x000f],
    );
    protect(&mut body, 1, &[("java/lang/String", 1)], Some(3));
    let run = |engine: &mut Engine, body: &Method| {
        execute_static(
            "Example",
            body,
            None,
            &[Register::Reference(value)],
            Some(engine),
        )
    };
    assert_eq!(run(&mut engine, &body).unwrap(), Returned::Word(2));
    body.code.as_mut().unwrap().units[0] = 0; // nop
    assert_eq!(run(&mut engine, &body).unwrap(), Returned::Word(1));
}

#[test]
fn a_callee_throw_is_caught_at_the_invoke_instruction_not_its_successor() {
    let mut engine = Engine::new().unwrap();
    let value = throwable(&mut engine);
    let parameter = "Ljava/lang/Throwable;";
    let source = invocation_result_source(parameter, true);
    let throwing_body = ordinary(
        "(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
        1,
        1,
        &[0x0027],
    );
    install_static_method(
        &mut engine,
        throwing_body,
        invocation_result_source(parameter, true),
    );
    let mut caller = ordinary(
        "(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
        2,
        1,
        &[0x1071, 0, 1, 0x0012, 0x0011, 0x000d, 0x0011],
    );
    caller.code.as_mut().unwrap().outgoing = 1;
    protect(&mut caller, 3, &[], Some(5));
    let args = [Register::Reference(value)];
    let result =
        execute_static("Example", &caller, Some(&source), &args, Some(&mut engine)).unwrap();
    assert_eq!(result, Returned::Reference(value));
    assert_eq!(engine.java_methods.execution_depth, 0);
    caller
        .code
        .as_mut()
        .unwrap()
        .exceptions
        .as_mut()
        .unwrap()
        .ranges[0]
        .start = 3;
    caller
        .code
        .as_mut()
        .unwrap()
        .exceptions
        .as_mut()
        .unwrap()
        .ranges[0]
        .end = 4;
    assert!(
        matches!(execute_static("Example",&caller,Some(&source),&args,Some(&mut engine)),
        Err(Error::UncaughtJavaException{object}) if object==value)
    );
    assert_eq!(engine.java_methods.execution_depth, 0);
}

#[test]
fn catch_all_cannot_consume_vm_failures_or_enter_move_exception_normally() {
    let mut engine = Engine::new().unwrap();
    // const-method-type v0, proto@0 or two nops before the handler.
    for opcode in [0x00ff, 0x0000] {
        let mut body = ordinary("()V", 1, 0, &[opcode, 0, 0x000d, 0x000e]);
        protect(&mut body, 2, &[], Some(2));
        let result = execute_static("Example", &body, None, &[], Some(&mut engine));
        if opcode == 0 {
            assert!(matches!(
                result,
                Err(Error::InvalidJavaBytecode { pc: 2, .. })
            ));
        } else {
            assert!(matches!(
                result,
                Err(Error::UnsupportedJavaBytecode { pc: 0, .. })
            ));
        }
        assert_eq!(engine.java_methods.execution_depth, 0);
    }
}

#[test]
fn jni_throw_requires_a_constructed_throwable_and_uncleared_exceptions_block_onload_success() {
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    let id = throwable(&mut e);
    e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
    jni::call(&mut e, 13).unwrap();
    assert_eq!(e.reg(0).unwrap(), u64::from(u32::MAX));
    let string = e.new_string("bad").unwrap();
    for invalid in [string, u64::MAX] {
        e.uc.reg_write(RegisterARM64::X1, invalid).unwrap();
        assert!(jni::call(&mut e, 13).is_err());
        assert!(jni::pending(&e).is_none());
    }
    e.uc.reg_write(RegisterARM64::X1, id).unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Allocated;
    assert!(jni::call(&mut e, 13).is_err());
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    jni::call(&mut e, 13).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    jni::call(&mut e, 15).unwrap();
    assert_eq!(e.reg(0).unwrap(), id);
    e.uc.reg_write(RegisterARM64::PC, e.done_stub).unwrap();
    e.set_ret(0x10006).unwrap();
    let mut returned = None;
    assert!(
        matches!(e.check_onload_return(1, &mut returned),Err(Error::UncaughtJavaException{object}) if object==id)
    );
    assert_eq!(jni::pending(&e), Some(id));
    jni::call(&mut e, 17).unwrap();
    e.set_ret(0x10006).unwrap();
    assert_eq!(returned, Some(0x10006));
    e.check_onload_return(1, &mut None).unwrap();
}

#[test]
fn caller_catches_after_callee_reentry_and_releases_only_its_own_monitor() {
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    // Use a constructed Throwable so the monitor has a real Object lock word.
    let object = crate::java::constructors::throwable::no_such_method(&mut e, "test").unwrap();
    let jni_monitor = |e: &mut Engine, slot| {
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, object).unwrap();
        jni::call(e, slot).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        assert_eq!(jni::pending(e), None);
    };
    jni_monitor(&mut e, 217);

    let parameter = "Ljava/lang/Throwable;";
    let descriptor = "(Ljava/lang/Throwable;)Ljava/lang/Throwable;";
    let source = invocation_result_source(parameter, true);
    let nested = ordinary(descriptor, 1, 1, &[0x001d, 0x001e, 0x0027]);
    install_static_method(&mut e, nested, invocation_result_source(parameter, true));
    let mut caller = ordinary(
        descriptor,
        2,
        1,
        &[
            0x011d, // monitor-enter v1
            0x1071, 0, 1, // invoke-static {v1}, method@0
            0x011e, 0x0012, 0x0011, // normal exit returns null
            0x000d, 0x011e, 0x0011, // catch-all: move-exception v0, exit v1, return v0
        ],
    );
    protect(&mut caller, 4, &[], Some(7));
    let code = caller.code.as_mut().unwrap();
    code.outgoing = 1;
    code.exceptions.as_mut().unwrap().ranges[0].start = 1;
    let args = [Register::Reference(object)];
    let result = execute_static("Example", &caller, Some(&source), &args, Some(&mut e)).unwrap();
    assert_eq!(result, Returned::Reference(object));
    assert_eq!(e.java_methods.execution_steps, 8);
    assert_eq!(e.java_methods.execution_depth, 0);
    jni_monitor(&mut e, 218);
    assert!(!crate::java::monitor::contended(&mut e, object).unwrap());
}

fn install_throwing_initializer(e: &mut Engine, object: u64) -> Arc<crate::java::source::Source> {
    use crate::java::values::Value;
    const TYPE: &str = "Ljava/lang/Throwable;";
    install_field_owner(e, TYPE, droidvm_apk::dex::InitialValue::Null);
    let source = Arc::new(static_field_source(TYPE));
    let class = e.java_methods.classes.get_mut("test/Class").unwrap();
    class.source = Some(Arc::clone(&source));
    class.static_values_applied = true;
    class
        .fields
        .insert(("method".into(), TYPE.into()), Value::Reference(object));
    // sget-object v0, field@0 recursively touches the class being initialized.
    // throw v0 either propagates the guest object or throws NPE for null.
    Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(method(1, &[0x0062, 0, 0x0027]));
    source
}

fn failed_initialization(e: &mut Engine) -> u64 {
    let tid = e.current_tid;
    let result = crate::java::classes::initialize_engine(e, "test/Class", tid);
    let Err(Error::UncaughtJavaException { object }) = result else {
        panic!("expected an uncaught guest exception, got {result:?}");
    };
    assert_eq!(e.java_methods.initialization_depth, 0);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(crate::jni::pending(e), None);
    object
}

fn throwable_field(e: &Engine, object: u64, name: &str, descriptor: &str) -> u64 {
    let key = ("java/lang/Throwable".into(), name.into(), descriptor.into());
    let crate::java::values::Value::Reference(id) = e.java_instances.values[&object].fields[&key]
    else {
        panic!("expected reference in Throwable.{name}");
    };
    id
}

#[test]
fn throw_null_in_initializer_wraps_a_fresh_null_pointer_exception() {
    let mut e = Engine::new().unwrap();
    install_throwing_initializer(&mut e, 0);
    let first = failed_initialization(&mut e);
    assert_eq!(
        e.java_instances.values[&first].class,
        "java/lang/ExceptionInInitializerError"
    );
    let cause = throwable_field(&e, first, "cause", "Ljava/lang/Throwable;");
    assert_eq!(
        e.java_instances.values[&cause].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(
        throwable_field(&e, cause, "detailMessage", "Ljava/lang/String;"),
        0
    );
    assert_eq!(e.java_methods.frames, Vec::new());
}

#[test]
fn failed_initializer_wraps_only_non_errors_and_reuses_the_saved_cause_without_replay() {
    use crate::java::constructors::throwable::{class_not_found, no_such_method};
    for is_error in [true, false] {
        let mut e = Engine::new().unwrap();
        let original = if is_error {
            no_such_method(&mut e, "example").unwrap()
        } else {
            class_not_found(&mut e, "example").unwrap()
        };
        install_throwing_initializer(&mut e, original);
        let first = failed_initialization(&mut e);
        assert_eq!(e.java_methods.execution_steps, 2);
        if is_error {
            assert_eq!(first, original);
        } else {
            assert_eq!(
                e.java_instances.values[&first].class,
                "java/lang/ExceptionInInitializerError"
            );
            assert_eq!(
                throwable_field(&e, first, "cause", "Ljava/lang/Throwable;"),
                original
            );
            assert_eq!(
                throwable_field(&e, first, "detailMessage", "Ljava/lang/String;"),
                0
            );
        }

        let mut previous = first;
        for _ in 0..2 {
            e.java_methods.execution_steps = 0;
            let next = failed_initialization(&mut e);
            assert_eq!(e.java_methods.execution_steps, 0);
            assert_ne!(next, previous);
            assert_eq!(
                e.java_instances.values[&next].class,
                "java/lang/NoClassDefFoundError"
            );
            assert_eq!(
                throwable_field(&e, next, "cause", "Ljava/lang/Throwable;"),
                first
            );
            let message = throwable_field(&e, next, "detailMessage", "Ljava/lang/String;");
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, message).unwrap()).unwrap(),
                "test.Class"
            );
            previous = next;
        }
    }
}

#[test]
fn sget_catches_the_original_initializer_error_at_the_access_instruction() {
    let mut e = Engine::new().unwrap();
    let original = crate::java::constructors::throwable::no_such_method(&mut e, "example").unwrap();
    let source = install_throwing_initializer(&mut e, original);
    let mut caller = ordinary(
        "()Ljava/lang/Throwable;",
        1,
        0,
        &[
            0x0062, 0, // sget-object v0, field@0
            0x0012, 0x0011, // normal path returns null
            0x000d, 0x0011, // move-exception v0; return-object v0
        ],
    );
    protect(&mut caller, 2, &[], Some(4));
    let result = execute_static("Example", &caller, Some(&source), &[], Some(&mut e)).unwrap();
    assert_eq!(result, Returned::Reference(original));
    assert_eq!(e.java_methods.execution_steps, 5);
    assert_eq!(e.java_methods.initialization_depth, 0);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(crate::jni::pending(&e), None);
}

#[test]
fn managed_wrappers_preserve_the_access_pc_and_method_across_retries() {
    use crate::java::arrays;
    let mut e = Engine::new().unwrap();
    let original =
        crate::java::constructors::throwable::class_not_found(&mut e, "missing").unwrap();
    let source = install_throwing_initializer(&mut e, original);
    let mut caller = ordinary(
        "()Ljava/lang/Throwable;",
        1,
        0,
        &[0, 0x0062, 0, 0x0011, 0x000d, 0x0011],
    );
    protect(&mut caller, 3, &[], Some(4));
    let mut cause = original;
    for (expected, steps) in [
        ("java/lang/ExceptionInInitializerError", 6),
        ("java/lang/NoClassDefFoundError", 4),
    ] {
        let Returned::Reference(error) = execute_static(
            "java/lang/Object",
            &caller,
            Some(&source),
            &[],
            Some(&mut e),
        )
        .unwrap() else {
            panic!("expected wrapped exception");
        };
        assert_eq!(e.java_instances.values[&error].class, expected);
        assert_eq!(
            throwable_field(&e, error, "cause", "Ljava/lang/Throwable;"),
            cause
        );
        let trace = throwable_field(&e, error, "backtrace", "Ljava/lang/Object;");
        assert_eq!(arrays::length(&e, trace).unwrap(), 2);
        assert_eq!(
            arrays::get_reference(&e, trace, 1).unwrap(),
            e.classes["java/lang/Object"]
        );
        let data = arrays::get_reference(&e, trace, 0).unwrap();
        assert_eq!(arrays::length(&e, data).unwrap(), 2);
        let slot = |index| {
            u64::from_le_bytes(
                arrays::element(&e, data, index)
                    .unwrap()
                    .1
                    .try_into()
                    .unwrap(),
            )
        };
        let key = crate::java::Key {
            class: "java/lang/Object".into(),
            name: caller.name.clone(),
            descriptor: caller.descriptor.clone(),
            is_static: true,
        };
        assert_eq!(slot(0), e.java_methods.trace_ids[&key]);
        assert_eq!(slot(1), 1);
        assert_eq!(e.java_methods.trace_ids.len(), 1);
        assert!(e.java_methods.ids.is_empty());
        assert_eq!(e.java_methods.execution_steps, steps);
        assert_eq!(e.java_methods.initialization_depth, 0);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        cause = error;
    }
}

#[test]
fn jni_field_lookups_propagate_initializer_failure_before_resolving_the_field() {
    use crate::{jni, RegisterARM64};
    // Even an instance lookup of this static field must initialize its class first.
    for slot in [94, 144] {
        let mut e = Engine::new().unwrap();
        let original =
            crate::java::constructors::throwable::no_such_method(&mut e, "example").unwrap();
        install_throwing_initializer(&mut e, original);
        let class = e.intern_class("test/Class").unwrap();
        let [name, descriptor] = ["method\0", "Ljava/lang/Throwable;\0"].map(|s| {
            let ptr = e.alloc_data(s.len() as u64, 1).unwrap();
            e.write(ptr, s.as_bytes()).unwrap();
            ptr
        });
        let query = |e: &mut Engine| {
            e.set_ret(u64::MAX).unwrap();
            e.uc.reg_write(RegisterARM64::X1, class).unwrap();
            e.uc.reg_write(RegisterARM64::X2, name).unwrap();
            e.uc.reg_write(RegisterARM64::X3, descriptor).unwrap();
            jni::call(e, slot).unwrap();
            assert_eq!(e.reg(0).unwrap(), 0);
            assert!(e.java_methods.field_ids.is_empty());
            assert_eq!(e.java_methods.field_keys, Vec::new());
            jni::pending(e).unwrap()
        };
        assert_eq!(query(&mut e), original);
        assert_eq!(e.java_methods.execution_steps, 2);
        jni::call(&mut e, 17).unwrap();
        assert_eq!(jni::pending(&e), None);
        e.java_methods.execution_steps = 0;
        let next = query(&mut e);
        assert_eq!(e.java_methods.execution_steps, 0);
        assert_eq!(
            e.java_instances.values[&next].class,
            "java/lang/NoClassDefFoundError"
        );
        assert_eq!(
            throwable_field(&e, next, "cause", "Ljava/lang/Throwable;"),
            original
        );
    }
}

fn assert_throw_null_exception(e: &Engine, object: u64, pc: u64) {
    use crate::java::arrays;
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, "java/lang/NullPointerException");
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(
        throwable_field(e, object, "detailMessage", "Ljava/lang/String;"),
        0
    );
    assert_eq!(
        throwable_field(e, object, "cause", "Ljava/lang/Throwable;"),
        object
    );
    let trace = throwable_field(e, object, "backtrace", "Ljava/lang/Object;");
    assert_eq!(arrays::length(e, trace).unwrap(), 2);
    assert_eq!(
        arrays::get_reference(e, trace, 1).unwrap(),
        e.classes["java/lang/Object"]
    );
    let data = arrays::get_reference(e, trace, 0).unwrap();
    assert_eq!(arrays::length(e, data).unwrap(), 2);
    assert_eq!(
        arrays::element(e, data, 1).unwrap(),
        ("[J", pc.to_le_bytes().as_slice())
    );
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(crate::jni::pending(e), None);
}

#[test]
fn throw_constant_zero_is_caught_as_a_null_pointer_exception_at_the_throw_pc() {
    let mut e = Engine::new().unwrap();
    let mut body = ordinary(
        "()Ljava/lang/Throwable;",
        1,
        0,
        &[0x0012, 0x0027, 0x000d, 0x0011],
    );
    protect(&mut body, 2, &[("java/lang/NullPointerException", 2)], None);
    let Returned::Reference(object) =
        execute_static("java/lang/Object", &body, None, &[], Some(&mut e)).unwrap()
    else {
        panic!("expected move-exception to return the caught object");
    };
    assert_throw_null_exception(&e, object, 1);
}

#[test]
fn throwing_a_null_reference_propagates_a_fresh_uncaught_exception_each_time() {
    let mut e = Engine::new().unwrap();
    let body = ordinary("(Ljava/lang/Throwable;)V", 1, 1, &[0x0027]);
    let mut previous = 0;
    for _ in 0..2 {
        let result = execute_static(
            "java/lang/Object",
            &body,
            None,
            &[Register::Reference(0)],
            Some(&mut e),
        );
        let Err(Error::UncaughtJavaException { object }) = result else {
            panic!("expected an uncaught guest exception, got {result:?}");
        };
        assert_ne!(object, previous);
        assert_throw_null_exception(&e, object, 0);
        previous = object;
    }
}

fn assert_divide_by_zero(setup: &[u16], instruction: &[u16]) {
    use crate::java::arrays;
    const ARITHMETIC: &str = "java/lang/ArithmeticException";
    let mut e = Engine::new().unwrap();
    let mut units = setup.to_vec();
    units.extend_from_slice(instruction);
    let end = u32::try_from(units.len()).unwrap();
    units.extend([
        0x0412, 0x0411, // normal path returns null
        0x040d, 0x0411, // move-exception v4; return-object v4
    ]);
    let mut body = ordinary("()Ljava/lang/Throwable;", 5, 0, &units);
    protect(&mut body, end, &[(ARITHMETIC, end + 2)], None);
    let result = execute_static("java/lang/Object", &body, None, &[], Some(&mut e));
    let Ok(Returned::Reference(object)) = result else {
        panic!("expected caught exception for {instruction:x?}, got {result:?}");
    };
    assert_ne!(object, 0, "normal return for {instruction:x?}");
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, ARITHMETIC);
    assert_eq!(instance.construction, Construction::Complete);
    let message = throwable_field(&e, object, "detailMessage", "Ljava/lang/String;");
    assert_eq!(
        String::from_utf16(&crate::strings::contents(&e, message).unwrap()).unwrap(),
        "divide by zero"
    );
    let trace = throwable_field(&e, object, "backtrace", "Ljava/lang/Object;");
    assert_eq!(arrays::length(&e, trace).unwrap(), 2);
    let data = arrays::get_reference(&e, trace, 0).unwrap();
    assert_eq!(arrays::length(&e, data).unwrap(), 2);
    let pc = u64::try_from(setup.len()).unwrap();
    assert_eq!(
        arrays::element(&e, data, 1).unwrap(),
        ("[J", pc.to_le_bytes().as_slice())
    );
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(crate::jni::pending(&e), None);
}

#[test]
fn int_division_and_remainder_by_zero_are_catchable_in_all_four_encodings() {
    let setup = [0x7012, 0x0112]; // v0 = 7, v1 = 0
    for opcode in [0x93, 0x94] {
        assert_divide_by_zero(&setup, &[opcode, 0x0100]);
        assert_divide_by_zero(&setup, &[0x1000 | (opcode + 0x20)]); // /2addr
        assert_divide_by_zero(&setup, &[opcode + 0x48, 0]); // /lit8
        assert_divide_by_zero(&setup, &[opcode + 0x40, 0]); // /lit16
    }
}

#[test]
fn long_division_and_remainder_by_zero_are_catchable_in_both_encodings() {
    let setup = [0x0016, 7, 0x0216, 0]; // v0:v1 = 7, v2:v3 = 0
    for opcode in [0x9e, 0x9f] {
        assert_divide_by_zero(&setup, &[opcode, 0x0200]);
        assert_divide_by_zero(&setup, &[0x2000 | (opcode + 0x20)]); // /2addr
    }
}
