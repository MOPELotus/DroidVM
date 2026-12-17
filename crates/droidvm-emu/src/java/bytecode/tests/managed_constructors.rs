// A managed constructor executes using its own file's method and field IDs.
use super::*;
use crate::java::{
    classes::{RuntimeClass, State},
    instances::Construction,
    source::Source,
    tests::minimal_dex,
    values::Value,
};
use crate::Engine;
use droidvm_apk::dex::{Class, Field};

const OWNER: &str = "test/Class";

fn constructor_source() -> Source {
    // The caller's method@0 is Class.<init>(I)V, but in this DEX method@0
    // is Object.<init>()V. Only this file has a field table.
    let mut bytes = minimal_dex();
    bytes.truncate(212);
    bytes[56..].fill(0);
    for (slot, value) in bytes[56..96].chunks_exact_mut(4).zip([
        7_u32, 112, // strings
        4, 140, // types
        2, 156, // prototypes
        1, 180, // fields
        2, 188, // methods
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "I",
        "Ljava/lang/Object;",
        "Ltest/Class;",
        "V",
        "VI",
        "value",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = bytes.len() as u32;
        bytes[112 + 4 * i..116 + 4 * i].copy_from_slice(&offset.to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
    }
    for (slot, value) in bytes[140..212].chunks_exact_mut(4).zip([
        1_u32,
        2,
        3,
        4, // I, Object, Class, V
        4,
        3,
        0, // ()V
        5,
        3,
        204, // (I)V
        2,
        6, // field: class/type = 2/0, name = 6
        1,
        0, // method@0: Object.<init>()V
        0x0001_0002,
        0, // method@1: Class.<init>(I)V
        1,
        0, // type_list: one parameter of type@0 (I), then padding
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    let length = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&length.to_le_bytes());
    Source::from_bytes("classes2.dex".into(), bytes).unwrap()
}

fn install(e: &mut Engine, super_call: u16) {
    // v1 = this, v2 = argument. Call Object.<init> using v1, then
    // iput v2, v1, field@0. Only the declaring class can write this field.
    let mut ctor = ordinary("(I)V", 3, 2, &[super_call, 0, 1, 0x1259, 0, 0x000e]);
    ctor.name = "<init>".into();
    ctor.access_flags = 0x1_0001; // public constructor
    ctor.code.as_mut().unwrap().outgoing = 1;
    let mut owner = RuntimeClass::new(Class {
        name: "Ltest/Class;".into(),
        parent: Some("Ljava/lang/Object;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![Field {
            name: "value".into(),
            descriptor: "I".into(),
            access_flags: 0x12, // private final
            is_static: false,
            initial_value: None,
            initial_value_explicit: false,
        }],
        methods: vec![ctor],
    })
    .unwrap();
    owner.source = Some(Arc::new(constructor_source()));
    e.java_methods.classes.insert(OWNER.into(), owner);
}

#[test]
fn both_direct_forms_run_the_super_constructor_and_store_the_incoming_word() {
    let caller = bootstrap_method_source("Ltest/Class;", "<init>", "V", "VI");
    // new-instance, const/16, invoke-direct or invoke-direct/range, return-void.
    // Packed operands are noncontiguous. The range starts beyond v15.
    for (registers, receiver, super_call, expected, units) in [
        (
            4,
            3,
            0x1070,
            -42,
            [0x0322, 0, 0x0113, 0xffd6, 0x2070, 0, 0x0013, 0x000e],
        ),
        (
            18,
            16,
            0x0176,
            1234,
            [0x1022, 0, 0x1113, 1234, 0x0276, 0, 16, 0x000e],
        ),
    ] {
        let mut e = Engine::new().unwrap();
        install(&mut e, super_call);
        let mut m = method(registers, &units);
        m.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&caller));
        assert_eq!(f.run_with_engine(Some(&mut e)).unwrap(), Returned::Void);
        let Register::Reference(id) = f.get(receiver).unwrap() else {
            panic!("constructor did not preserve the new-instance reference");
        };
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, OWNER);
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains(OWNER));
        assert_eq!(
            instance.fields[&(OWNER.into(), "value".into(), "I".into())],
            Value::Int(expected)
        );
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(e.java_methods.execution_depth, 0);
    }
}

#[test]
fn throwing_constructor_keeps_the_original_exception_and_cannot_be_retried() {
    use crate::java::{constructors::throwable, method_ids, Key};
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    install(&mut e, 0x1070);
    let class = e.java_methods.classes.get_mut(OWNER).unwrap();
    let ctor = &mut Arc::get_mut(&mut class.definition).unwrap().methods[0];
    ctor.descriptor = "(Ljava/lang/Throwable;)V".into();
    ctor.code.as_mut().unwrap().units = vec![0x1070, 0, 1, 0x0227]; // super(), throw v2
    let key = Key {
        class: OWNER.into(),
        name: ctor.name.clone(),
        descriptor: ctor.descriptor.clone(),
        is_static: false,
    };
    let id = method_ids::intern(&mut e, &key).unwrap();
    let mirror = e.intern_class(OWNER).unwrap();
    let thrown = throwable::no_such_method(&mut e, "from constructor").unwrap();
    e.uc.reg_write(RegisterARM64::X1, mirror).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    e.uc.reg_write(RegisterARM64::X3, thrown).unwrap();
    e.set_ret(u64::MAX).unwrap();
    jni::call(&mut e, 28).unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    assert_eq!(jni::pending(&e), Some(thrown));
    jni::call(&mut e, 17).unwrap();
    let (&failed, instance) = e
        .java_instances
        .values
        .iter()
        .find(|(_, v)| v.class == OWNER)
        .unwrap();
    assert_eq!(instance.construction, Construction::Failed);
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    assert!(!instance.constructed_owners.contains(OWNER));
    e.uc.reg_write(RegisterARM64::X1, failed).unwrap();
    e.uc.reg_write(RegisterARM64::X2, mirror).unwrap();
    e.uc.reg_write(RegisterARM64::X3, id).unwrap();
    e.uc.reg_write(RegisterARM64::X4, thrown).unwrap();
    assert!(jni::call(&mut e, 91).is_err());
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
}

fn new_delegating_object(e: &mut Engine, repeat: bool) -> Result<u64, Error> {
    use crate::java::{method_ids, Key};
    use crate::{jni, RegisterARM64};

    install(e, 0x1070);
    // v1 = this, v0 = 1234. The enclosing constructor delegates to this(I).
    let mut units = vec![0x0013, 1234, 0x2070, 1, 1];
    if repeat {
        // A second delegation must fail before it can overwrite the first value.
        units.extend([0x0013, 5678, 0x2070, 1, 1]);
    }
    units.push(0x000e);
    let mut ctor = ordinary("()V", 2, 1, &units);
    ctor.name = "<init>".into();
    ctor.access_flags = 0x1_0001;
    ctor.code.as_mut().unwrap().outgoing = 2;
    let key = Key {
        class: OWNER.into(),
        name: ctor.name.clone(),
        descriptor: ctor.descriptor.clone(),
        is_static: false,
    };
    let class = e.java_methods.classes.get_mut(OWNER).unwrap();
    Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(ctor);
    let id = method_ids::intern(e, &key).unwrap();
    let mirror = e.intern_class(OWNER).unwrap();
    e.uc.reg_write(RegisterARM64::X1, mirror).unwrap();
    e.uc.reg_write(RegisterARM64::X2, id).unwrap();
    e.set_ret(u64::MAX).unwrap();
    jni::call(e, 28)?;
    e.reg(0)
}

#[test]
fn jni_new_object_completes_after_delegation_to_a_sibling_constructor() {
    let mut e = Engine::new().unwrap();
    let object = new_delegating_object(&mut e, false).unwrap();
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, OWNER);
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    assert!(instance.constructed_owners.contains(OWNER));
    assert_eq!(
        instance.fields[&(OWNER.into(), "value".into(), "I".into())],
        Value::Int(1234)
    );
    assert_eq!(crate::jni::pending(&e), None);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(e.java_methods.execution_depth, 0);
}

#[test]
fn repeated_delegation_fails_before_the_second_field_write() {
    let mut e = Engine::new().unwrap();
    assert!(matches!(
        new_delegating_object(&mut e, true),
        Err(Error::InvalidJavaMethod(_))
    ));
    let instance = e
        .java_instances
        .values
        .values()
        .find(|i| i.class == OWNER)
        .unwrap();
    assert_eq!(instance.construction, Construction::Failed);
    assert_eq!(
        instance.fields[&(OWNER.into(), "value".into(), "I".into())],
        Value::Int(1234)
    );
    assert_eq!(crate::jni::pending(&e), None);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(e.java_methods.execution_depth, 0);
}

fn host_engine() -> Engine {
    let mut e = Engine::new().unwrap();
    crate::jni::install_jvm(&mut e).unwrap();
    crate::jni::install_env(&mut e).unwrap();
    install(&mut e, 0x1070);
    e
}

#[test]
fn host_constructor_writes_the_guest_field() {
    let mut e = host_engine();
    let id = e
        .construct_native_receiver(OWNER, &[crate::NativeArgument::Int(42)])
        .unwrap();
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Complete
    );
    let field = droidvm_apk::dex::MemberReference {
        owner: "Ltest/Class;".into(),
        name: "value".into(),
        descriptor: "I".into(),
    };
    assert!(matches!(
        crate::java::fields::read_instance(&mut e, OWNER, &field, 0, id).unwrap(),
        crate::java::fields::Operand::Word(42)
    ));
}

#[test]
fn host_constructor_rejects_missing_overloads_and_abstract_classes() {
    let mut e = host_engine();
    assert!(
        matches!(e.construct_native_receiver(OWNER,&[]),Err(Error::InvalidJavaMethod(s)) if s.contains("no matching"))
    );
    Arc::get_mut(&mut e.java_methods.classes.get_mut(OWNER).unwrap().definition)
        .unwrap()
        .access_flags |= 0x400;
    assert!(
        matches!(e.construct_native_receiver(OWNER,&[crate::NativeArgument::Int(1)]),Err(Error::InvalidJavaMethod(s)) if s.contains("concrete"))
    );
}

#[test]
fn host_constructor_propagates_throw_and_marks_receiver_failed() {
    let mut e = host_engine();
    let class = e.java_methods.classes.get_mut(OWNER).unwrap();
    let ctor = &mut Arc::get_mut(&mut class.definition).unwrap().methods[0];
    ctor.descriptor = "(Ljava/lang/Throwable;)V".into();
    ctor.code.as_mut().unwrap().units = vec![0x1070, 0, 1, 0x0227];
    let thrown =
        crate::java::constructors::throwable::no_such_method(&mut e, "from constructor").unwrap();
    assert!(matches!(
        e.construct_native_receiver(OWNER, &[crate::NativeArgument::Reference(thrown)]),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert!(e
        .java_instances
        .values
        .values()
        .any(|v| v.class == OWNER && v.construction == Construction::Failed));
}

// Declare one public instance method on the installed class. The body reads
// the same private `value` field the constructor wrote: v0 = result, v1 = this,
// so `iget v0, v1, field@0` followed by `return v0`.
fn install_reader(e: &mut Engine) {
    let mut reader = ordinary("()I", 2, 1, &[0x1052, 0, 0x000f]);
    reader.name = "read".into();
    reader.access_flags = 1;
    let class = e.java_methods.classes.get_mut(OWNER).unwrap();
    Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(reader);
}

#[test]
fn host_instance_call_runs_the_declared_body_and_returns_its_value() {
    let mut e = host_engine();
    install_reader(&mut e);
    let id = e
        .construct_native_receiver(OWNER, &[crate::NativeArgument::Int(42)])
        .unwrap();
    assert_eq!(
        e.call_instance_java(OWNER, "read", "()I", id, &[]).unwrap(),
        crate::NativeReturn::Int(42)
    );
    assert!(crate::jni::pending(&e).is_none());
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(e.java_methods.execution_depth, 0);
}

#[test]
fn host_instance_call_rejects_an_unconstructed_or_foreign_receiver() {
    let mut e = host_engine();
    install_reader(&mut e);
    // An allocated but unconstructed receiver is refused: the body may read
    // fields a constructor would have set.
    let allocated = e.allocate_native_receiver(OWNER).unwrap();
    assert!(
        matches!(e.call_instance_java(OWNER, "read", "()I", allocated, &[]),
            Err(Error::InvalidJavaMethod(s)) if s.contains("not constructed"))
    );
    // Null is refused before any frame is prepared.
    assert!(matches!(e.call_instance_java(OWNER, "read", "()I", 0, &[]),
            Err(Error::InvalidJavaMethod(s)) if s.contains("null or not an instance")));
    // A receiver of another class is refused by the assignability check.
    let other =
        crate::java::instances::allocate(&mut e, "java/lang/Object", "Ljava/lang/Object;").unwrap();
    assert!(
        matches!(e.call_instance_java(OWNER, "read", "()I", other, &[]),
            Err(Error::InvalidJavaMethod(s)) if s.contains("null or not an instance"))
    );
}

#[test]
fn host_instance_call_rejects_bad_lookups_before_entering_a_frame() {
    let mut e = host_engine();
    install_reader(&mut e);
    let id = e
        .construct_native_receiver(OWNER, &[crate::NativeArgument::Int(1)])
        .unwrap();
    // A constructor is not an ordinary instance method.
    assert!(matches!(
        e.call_instance_java(
            OWNER,
            "<init>",
            "(I)V",
            id,
            &[crate::NativeArgument::Int(1)]
        ),
        Err(Error::InvalidJavaMethod(_))
    ));
    // The argument count must match the descriptor.
    assert!(
        matches!(e.call_instance_java(OWNER, "read", "()I", id, &[crate::NativeArgument::Int(1)]),
            Err(Error::InvalidJavaMethod(s)) if s.contains("argument count"))
    );
    // A bootstrap class is never a host entry point.
    assert!(
        matches!(e.call_instance_java("java/lang/Object", "toString", "()Ljava/lang/String;", id, &[]),
            Err(Error::InvalidJavaMethod(s)) if s.contains("application class"))
    );
    // An undeclared method cannot be entered.
    assert!(e
        .call_instance_java(OWNER, "absent", "()I", id, &[])
        .is_err());
}
