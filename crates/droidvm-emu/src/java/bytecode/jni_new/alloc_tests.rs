//! JNI `AllocObject` through raw mirrors and guest reference handles.
use super::tests::dispatch;
use crate::java::{classes::State, instances::Construction, values::Value};
use crate::{jni, strings, Engine, Error, RegisterARM64};

const LIST: &str = "java/util/ArrayList";

#[test]
fn alloc_object_initializes_array_list_and_leaves_the_instance_unconstructed() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(LIST).unwrap();
    assert_eq!(e.java_methods.classes[LIST].state, State::Uninitialized);
    let object = dispatch(&mut e, 27, class, 0, 0).unwrap();
    let runtime = &e.java_methods.classes[LIST];
    assert_eq!(runtime.state, State::Initialized);
    let elements = "[Ljava/lang/Object;";
    let Value::Reference(shared) =
        runtime.fields[&("DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(), elements.into())]
    else {
        panic!("ArrayList default storage missing");
    };
    assert_ne!(shared, 0);
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, LIST);
    assert_eq!(instance.construction, Construction::Allocated);
    assert!(instance.constructed_owners.is_empty());
    assert_eq!(
        instance.fields[&(LIST.into(), "elementData".into(), elements.into())],
        Value::Reference(0)
    );
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn alloc_string_produces_distinct_empty_strings() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let first = dispatch(&mut e, 27, class, 0, 0).unwrap();
    let second = dispatch(&mut e, 27, class, 0, 0).unwrap();
    assert_ne!(first, second);
    for object in [first, second] {
        assert!(strings::contents(&e, object).unwrap().is_empty());
    }
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn guest_alloc_accepts_a_global_class_and_returns_a_deletable_local() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let (env, _) = jni::install_env(&mut e).unwrap();
    let class = e.intern_class(LIST).unwrap();
    let guest = |e: &mut Engine, slot, input| {
        e.set_ret(env).unwrap();
        e.uc.reg_write(RegisterARM64::X1, input).unwrap();
        jni::guest_call(e, slot).unwrap();
        e.reg(0).unwrap()
    };
    let global = guest(&mut e, 21, class);
    assert_eq!(guest(&mut e, 232, global), 2);
    let local = guest(&mut e, 27, global);
    assert_eq!(guest(&mut e, 232, local), 1);
    let object = jni::resolve_reference(&e, local).unwrap();
    assert_ne!(object, local);
    assert_eq!(e.java_instances.values[&object].class, LIST);
    guest(&mut e, 23, local);
    assert!(jni::resolve_reference(&e, local).is_err());
    assert_eq!(jni::resolve_reference(&e, global).unwrap(), class);
    guest(&mut e, 22, global);
    assert!(jni::resolve_reference(&e, global).is_err());
}

#[test]
fn invalid_mirrors_and_pending_exceptions_block_allocation() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(LIST).unwrap();
    let text = e.new_string("not a class").unwrap();
    for invalid in [0, text] {
        assert!(dispatch(&mut e, 27, invalid, 0, 0).is_err());
        assert_eq!(jni::pending(&e), None);
    }
    let original =
        crate::java::constructors::throwable::no_such_method(&mut e, "original").unwrap();
    jni::raise(&mut e, original).unwrap();
    assert!(matches!(
        dispatch(&mut e, 27, class, 0, 0),
        Err(Error::JniContext(_))
    ));
    assert_eq!(jni::pending(&e), Some(original));
    assert_eq!(e.java_methods.classes[LIST].state, State::Uninitialized);
}

#[test]
fn nonvirtual_constructor_completes_the_allocated_atomic_boolean_exactly_once() {
    const ATOMIC: &str = "java/util/concurrent/atomic/AtomicBoolean";
    let mut e = Engine::new().unwrap();
    let class = e.intern_class(ATOMIC).unwrap();
    let wrong = e.intern_class(LIST).unwrap();
    let field = (ATOMIC.into(), "value".into(), "I".into());
    let argument = e.alloc_data(8, 8).unwrap();
    let list = e.alloc_data(32, 16).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, argument).unwrap();

    for slot in 91..=93 {
        for initial in [false, true] {
            let object = dispatch(&mut e, 27, class, 0, 0).unwrap();
            let id = super::tests::lookup(&mut e, class, "(Z)V").unwrap();
            assert_ne!(id, 0);
            let next = e.objects.next;
            let invoke = |e: &mut Engine, mirror, value: bool| {
                let word = u64::from(value);
                e.write_u64(argument, word).unwrap();
                let x4 = match slot {
                    91 => word,
                    92 => list,
                    _ => argument,
                };
                e.uc.reg_write(RegisterARM64::X4, x4).unwrap();
                dispatch(e, slot, object, mirror, id)
            };

            assert!(invoke(&mut e, wrong, true).is_err());
            let allocated = &e.java_instances.values[&object];
            assert_eq!(allocated.construction, Construction::Allocated);
            assert!(allocated.constructed_owners.is_empty());
            assert_eq!(allocated.fields[&field], Value::Int(0));

            invoke(&mut e, class, initial).unwrap();
            let complete = &e.java_instances.values[&object];
            assert_eq!(complete.class, ATOMIC);
            assert_eq!(complete.construction, Construction::Complete);
            assert!(complete.constructed_owners.contains("java/lang/Object"));
            assert!(complete.constructed_owners.contains(ATOMIC));
            assert_eq!(complete.fields[&field], Value::Int(i32::from(initial)));

            assert!(invoke(&mut e, class, !initial).is_err());
            let after = &e.java_instances.values[&object];
            assert_eq!(after.construction, Construction::Complete);
            assert_eq!(after.fields[&field], Value::Int(i32::from(initial)));
            assert_eq!(e.objects.next, next);
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn random_alloc_nonvirtual_matches_engine_and_preserves_receiver() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/util/Random").unwrap();
    let ctor = super::tests::lookup(&mut e, class, "(J)V").unwrap();
    let object = dispatch(&mut e, 27, class, 0, 0).unwrap();
    assert_eq!(
        e.java_instances.values[&object].construction,
        Construction::Allocated
    );
    e.uc.reg_write(RegisterARM64::X4, 123).unwrap();
    dispatch(&mut e, 91, object, class, ctor).unwrap();
    assert_eq!(
        e.java_instances.values[&object].construction,
        Construction::Complete
    );
    let control = e.new_java_random(Some(123)).unwrap();
    for _ in 0..5 {
        assert_eq!(
            e.java_random_next_int(object).unwrap(),
            e.java_random_next_int(control).unwrap()
        );
    }
    assert!(dispatch(&mut e, 91, object, class, ctor).is_err());
}
