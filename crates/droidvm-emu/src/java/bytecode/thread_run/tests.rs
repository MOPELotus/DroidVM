use super::*;
use crate::java::{
    bytecode::{
        execute_static,
        tests::{bootstrap_method_source, ordinary},
        Returned,
    },
    classes::RuntimeClass,
    constructors::assign,
    instances::{self, Construction},
};
use droidvm_apk::dex::Class;
use std::sync::Arc;

const PEER: &str = "Ljava/lang/Thread;";

fn instance(e: &mut Engine, name: &str) -> u64 {
    let id = instances::allocate(e, "java/lang/Object", name).unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    id
}

fn install(e: &mut Engine, name: &str, parent: &str, body: &[u16]) -> u64 {
    let mut method = ordinary("()V", 1, 1, body);
    method.name = "run".into();
    method.access_flags = 1;
    method.code.as_mut().unwrap().outgoing = 1;
    let mut class = RuntimeClass::new(Class {
        name: format!("L{name};"),
        parent: Some(parent.into()),
        interfaces: if parent == PEER {
            vec![]
        } else {
            vec![RUNNABLE.into()]
        },
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![method],
    })
    .unwrap();
    class.source = Some(Arc::new(bootstrap_method_source(PEER, "run", "V", "V")));
    e.java_methods.classes.insert(name.into(), class);
    instance(e, &format!("L{name};"))
}

fn set_target(e: &mut Engine, peer: u64, id: u64) {
    assign(e, peer, THREAD, "target", RUNNABLE, Value::Reference(id)).unwrap();
}

fn invoke(e: &mut Engine, receiver: u64, owner: &str, opcode: u16) -> Result<Returned, Error> {
    let source = bootstrap_method_source(owner, "run", "V", "V");
    let mut method = ordinary("(Ljava/lang/Object;)V", 1, 1, &[opcode, 0, 0, 0x000e]);
    method.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "java/lang/Object",
        &method,
        Some(&source),
        &[Register::Reference(receiver)],
        Some(e),
    )
}

fn throws_null(e: &mut Engine, receiver: u64, owner: &str, opcode: u16) {
    let err = invoke(e, receiver, owner, opcode).unwrap_err();
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
}

#[test]
fn virtual_and_interface_run_select_the_override_or_follow_the_target() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let tid = e.current_tid;
    let task = install(&mut e, "test/Task", "Ljava/lang/Object;", &[0x0012, 0x0027]);
    let peer = instance(&mut e, PEER);
    let child = install(&mut e, "test/Override", PEER, &[0x000e]);
    set_target(&mut e, child, task);
    for (owner, opcode) in [
        (PEER, 0x106e),
        (PEER, 0x0174),
        (RUNNABLE, 0x1072),
        (RUNNABLE, 0x0178),
    ] {
        set_target(&mut e, peer, 0);
        assert_eq!(invoke(&mut e, peer, owner, opcode).unwrap(), Returned::Void);
        set_target(&mut e, peer, task);
        throws_null(&mut e, peer, owner, opcode);
        throws_null(&mut e, 0, owner, opcode);
        assert_eq!(
            invoke(&mut e, child, owner, opcode).unwrap(),
            Returned::Void
        );
        assert_eq!(e.current_tid, tid);
    }
    throws_null(&mut e, task, RUNNABLE, 0x1072);
    assert!(invoke(&mut e, task, PEER, 0x106e).is_err());
    assert!(invoke(&mut e, peer, PEER, 0x1072).is_err());
    assert!(invoke(&mut e, peer, RUNNABLE, 0x106e).is_err());
}

#[test]
fn super_run_follows_nested_thread_targets_and_rejects_cycles() {
    for opcode in [0x106f, 0x0175] {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let task = install(&mut e, "test/Task", "Ljava/lang/Object;", &[0x0012, 0x0027]);
        let child = install(&mut e, "test/Delegating", PEER, &[opcode, 0, 0, 0x000e]);
        let peer = instance(&mut e, PEER);
        set_target(&mut e, child, peer);
        set_target(&mut e, peer, task);
        throws_null(&mut e, child, PEER, 0x106e);
        set_target(&mut e, peer, peer);
        assert!(
            matches!(invoke(&mut e,child,PEER,0x106e),Err(Error::InvalidJavaMethod(s)) if s.contains("depth"))
        );
        assert!(invoke(&mut e, child, PEER, opcode).is_err());
    }
}

#[test]
fn entry_uses_the_most_derived_body_and_propagates_exceptions() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let peer = instance(&mut e, PEER);
    let task = install(&mut e, "test/Task", "Ljava/lang/Object;", &[0x0012, 0x0027]);
    let child = install(&mut e, "test/Child", PEER, &[0x000e]);
    crate::java::run_thread(&mut e, peer).unwrap();
    set_target(&mut e, child, task);
    crate::java::run_thread(&mut e, child).unwrap();
    set_target(&mut e, peer, task);
    assert!(matches!(
        crate::java::run_thread(&mut e, peer),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert!(crate::java::run_thread(&mut e, task).is_err());
}

#[test]
fn jni_call_void_method_variants_dispatch_on_the_invoking_thread() {
    use crate::{jni, RegisterARM64};
    let mut e = Engine::new().unwrap();
    let main = jni::start_main(&mut e).unwrap();
    let env = jni::install_env(&mut e).unwrap().0;
    let class = e.intern_class(THREAD).unwrap();
    let names = e.alloc_data(8, 8).unwrap();
    e.write(names, b"run\0()V\0").unwrap();
    let call = |e: &mut Engine, slot, peer, a, b| {
        e.set_ret(env)?;
        e.uc.reg_write(RegisterARM64::X1, peer)?;
        e.uc.reg_write(RegisterARM64::X2, a)?;
        e.uc.reg_write(RegisterARM64::X3, b)?;
        jni::guest_call(e, slot)?;
        e.reg(0)
    };
    let id = call(&mut e, 33, class, names, names + 4).unwrap();
    assert_ne!(id, 0);
    let task = install(&mut e, "test/Task", "Ljava/lang/Object;", &[0x0012, 0x0027]);
    let child = install(&mut e, "test/Child", PEER, &[0x000e]);
    set_target(&mut e, child, task);
    let peer = call(&mut e, 25, main, 0, 0).unwrap();
    let inherited = call(&mut e, 25, child, 0, 0).unwrap();
    for slot in 91..=93 {
        e.uc.reg_write(RegisterARM64::X4, 0).unwrap();
        // The override returns immediately. The superclass must enter the throwing task.
        assert!(matches!(
            call(&mut e, slot, inherited, class, id),
            Err(Error::UncaughtJavaException { .. })
        ));
        let wrong = e.intern_class("java/lang/Object").unwrap();
        assert!(matches!(
            call(&mut e, slot, inherited, wrong, id),
            Err(Error::InvalidJavaMethod(_))
        ));
    }
    for slot in 61..=63 {
        set_target(&mut e, main, 0);
        call(&mut e, slot, peer, id, 0).unwrap();
        call(&mut e, slot, inherited, id, 0).unwrap();
        set_target(&mut e, main, task);
        assert!(matches!(
            call(&mut e, slot, peer, id, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
