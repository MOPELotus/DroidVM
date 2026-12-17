use super::*;
use crate::java::{
    bytecode::tests::{frame, method},
    constructors::assign,
    thread_current,
    values::Value,
};
const THREAD: &str = "java/lang/Thread";
const TYPE: &str = "Ljava/lang/Thread;";
const RUNTIME: &str = "Ljava/lang/Runnable;";
const CTOR: &str = "(Ljava/lang/Runnable;)V";

fn runnable_source() -> Source {
    crate::java::bytecode::tests::bootstrap_method_source(TYPE, "<init>", "V", "VL")
}

fn call(e: &mut Engine, id: u64, argument: Register, range: bool) -> Result<(), Error> {
    let source = runnable_source();
    let mut m = method(
        2,
        if range {
            &[0x0276, 0, 0, 0xe]
        } else {
            &[0x2070, 0, 0x10, 0xe]
        },
    );
    m.code.as_mut().unwrap().outgoing = 2;
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(&source));
    f.registers[0] = Register::Reference(id);
    f.registers[1] = argument;
    f.run_with_engine(Some(e)).map(|_| ())
}
fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Value {
    e.java_instances.values[&id].fields[&(THREAD.into(), name.into(), ty.into())].clone()
}
fn group_count(e: &Engine, group: u64, name: &str) -> Value {
    e.java_instances.values[&group].fields
        [&("java/lang/ThreadGroup".into(), name.into(), "I".into())]
        .clone()
}

#[test]
fn direct_and_range_inherit_parent_without_starting_or_attaching() {
    let mut e = Engine::new().unwrap();
    let parent = crate::jni::start_main(&mut e).unwrap();
    let Value::Reference(group) = field(&e, parent, "group", "Ljava/lang/ThreadGroup;") else {
        panic!()
    };
    assign(&mut e, parent, THREAD, "priority", "I", Value::Int(8)).unwrap();
    assign(&mut e, parent, THREAD, "daemon", "Z", Value::Boolean(true)).unwrap();
    let mut locks = std::collections::HashSet::new();
    for (index, target) in [(0, parent), (1, 0)] {
        let id = instances::allocate(&mut e, "Example", TYPE).unwrap();
        let arg = if target == 0 {
            Register::Word(0)
        } else {
            Register::Reference(target)
        };
        call(&mut e, id, arg, index == 1).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains(THREAD));
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        for (key, ty, value) in [
            ("target", RUNTIME, Value::Reference(target)),
            ("nativePeer", "J", Value::Long(0)),
            ("started", "Z", Value::Boolean(false)),
            ("priority", "I", Value::Int(8)),
            ("daemon", "Z", Value::Boolean(true)),
            ("stackSize", "J", Value::Long(0)),
            ("tid", "J", Value::Long(2 + i64::from(index))),
            ("group", "Ljava/lang/ThreadGroup;", Value::Reference(group)),
        ] {
            assert_eq!(field(&e, id, key, ty), value);
        }
        for key in ["lock", "blockerLock"] {
            let Value::Reference(lock) = field(&e, id, key, "Ljava/lang/Object;") else {
                panic!()
            };
            assert!(locks.insert(lock));
            assert_eq!(
                e.java_instances.values[&lock].construction,
                Construction::Complete
            );
        }
        let Value::Reference(name) = field(&e, id, "name", "Ljava/lang/String;") else {
            panic!()
        };
        let name = String::from_utf16(&crate::strings::contents(&e, name).unwrap()).unwrap();
        assert_eq!(name, format!("Thread-{index}"));
        assert_eq!(thread_current::current(&e).unwrap(), parent);
        assert!(call(&mut e, id, arg, false).is_err());
        assert_eq!(
            group_count(&e, group, "nUnstartedThreads"),
            Value::Int(index + 1)
        );
        assert_eq!(group_count(&e, group, "nthreads"), Value::Int(1));
    }
}

#[test]
fn surviving_dex_constructor_and_inlined_call_keep_the_actual_thread_subclass() {
    let mut e = Engine::new().unwrap();
    let parent = crate::jni::start_main(&mut e).unwrap();
    let mut m = method(2, &[0x2070, 0, 0x10, 0xe]);
    m.name = "<init>".into();
    m.descriptor = CTOR.into();
    m.access_flags = 0x10001;
    m.code.as_mut().unwrap().incoming = 2;
    m.code.as_mut().unwrap().outgoing = 2;
    let mut class = RuntimeClass::new(Class {
        name: "Ltest/Worker;".into(),
        parent: Some(TYPE.into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![m],
    })
    .unwrap();
    class.source = Some(Arc::new(runnable_source()));
    e.java_methods.classes.insert("test/Worker".into(), class);
    for inline in [false, true] {
        let id = instances::allocate(&mut e, "Example", "Ltest/Worker;").unwrap();
        if inline {
            call(&mut e, id, Register::Reference(parent), false).unwrap();
        } else {
            let ctor = MemberReference {
                owner: "Ltest/Worker;".into(),
                name: "<init>".into(),
                descriptor: CTOR.into(),
            };
            let mut f = prepare(
                &mut e,
                None,
                &ctor,
                &[Register::Reference(id), Register::Reference(parent)],
            )
            .unwrap()
            .unwrap();
            f.begin_constructor(&mut e);
            f.run_with_engine(Some(&mut e)).unwrap();
        }
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.class, "test/Worker");
        assert_eq!(obj.construction, Construction::Complete);
        assert_eq!(obj.constructed_owners.contains("test/Worker"), !inline);
        assert!(obj.constructed_owners.contains(THREAD));
        assert_eq!(field(&e, id, "target", RUNTIME), Value::Reference(parent));
    }
}

#[test]
fn invalid_target_cannot_consume_a_name_or_reserve_a_group_entry() {
    let mut e = Engine::new().unwrap();
    let parent = crate::jni::start_main(&mut e).unwrap();
    let Value::Reference(group) = field(&e, parent, "group", "Ljava/lang/ThreadGroup;") else {
        panic!()
    };
    let id = instances::allocate(&mut e, "Example", TYPE).unwrap();
    let text = e.new_string("not runnable").unwrap();
    for wrong in [
        Register::Reference(text),
        Register::Reference(id),
        Register::Word(1),
    ] {
        assert!(call(&mut e, id, wrong, false).is_err());
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Allocated
        );
        assert_eq!(group_count(&e, group, "nUnstartedThreads"), Value::Int(0));
        assert_eq!(
            e.java_methods.classes[THREAD].fields[&("threadInitNumber".into(), "I".into())],
            Value::Int(0)
        );
    }
}
