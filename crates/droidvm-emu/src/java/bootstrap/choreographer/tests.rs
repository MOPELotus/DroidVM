use super::*;
use crate::{
    java::{classes, values::Value},
    jni, QueueBuild,
};

fn start(e: &mut Engine) -> Result<(), Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)
}
fn call(e: &mut Engine, name: &str) -> Result<Returned, Error> {
    let method = definitions(OWNER).find(|m| m.name == name).unwrap();
    invoke(e, &method, &[])
}
fn reference(e: &mut Engine, name: &str, ty: &str) -> u64 {
    let Operand::Reference(v) = read(e, name, ty, 2).unwrap() else {
        panic!()
    };
    v
}

#[test]
fn absent_properties_use_source_defaults_only_after_explicit_binding() {
    let mut e = Engine::new().unwrap();
    assert!(matches!(start(&mut e), Err(Error::DeviceProfile(_))));
    let mut e = Engine::new().unwrap();
    e.configure_choreographer_properties(None, None, None)
        .unwrap();
    assert!(e
        .configure_choreographer_properties(Some(false), None, None)
        .is_err());
    start(&mut e).unwrap();
    for name in ["USE_VSYNC", "USE_FRAME_TIME"] {
        assert_eq!(read(&mut e, name, "Z", 3).unwrap(), Operand::Word(1));
    }
    assert_eq!(
        read(&mut e, "SKIPPED_FRAME_WARNING_LIMIT", "I", 0).unwrap(),
        Operand::Word(30)
    );
    assert_eq!(call(&mut e, "getFrameDelay").unwrap(), Returned::Wide(10));
    let tokens = ["FRAME_CALLBACK_TOKEN", "VSYNC_CALLBACK_TOKEN"]
        .map(|name| reference(&mut e, name, "Ljava/lang/Object;"));
    assert_ne!(tokens[0], tokens[1]);
    for id in tokens {
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
    }
    let titles = reference(&mut e, "CALLBACK_TRACE_TITLES", TITLES);
    assert_eq!(arrays::length(&e, titles).unwrap(), 5);
    for (i, name) in [
        "input",
        "animation",
        "insets_animation",
        "traversal",
        "commit",
    ]
    .into_iter()
    .enumerate()
    {
        let id = arrays::get_reference(&e, titles, i as i32).unwrap();
        assert_eq!(
            id,
            e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
    }
}

#[test]
fn missing_looper_throws_and_a_failed_retry_publishes_no_instance() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    e.configure_choreographer_properties(Some(false), Some(false), Some(-2))
        .unwrap();
    start(&mut e).unwrap();
    for name in ["USE_VSYNC", "USE_FRAME_TIME"] {
        assert_eq!(read(&mut e, name, "Z", 3).unwrap(), Operand::Word(0));
    }
    assert_eq!(
        read(&mut e, "SKIPPED_FRAME_WARNING_LIMIT", "I", 0).unwrap(),
        Operand::Word((-2i32) as u32)
    );
    let keys = ["sThreadInstance", "sSfThreadInstance"].map(|name| reference(&mut e, name, KEY));
    assert_ne!(keys[0], keys[1]);
    let hashes = keys.map(|id| {
        e.java_instances.values[&id].fields
            [&(LOCAL.into(), "threadLocalHashCode".into(), "I".into())]
            .clone()
    });
    assert_ne!(hashes[0], hashes[1]);
    for name in ["getInstance", "getSfInstance"] {
        let Err(Error::UncaughtJavaException { object }) = call(&mut e, name) else {
            panic!()
        };
        let ex = &e.java_instances.values[&object];
        assert_eq!(ex.class, "java/lang/IllegalStateException");
        let Value::Reference(msg) = ex.fields[&(
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        )] else {
            panic!()
        };
        assert_eq!(
            String::from_utf16(&crate::strings::contents(&e, msg).unwrap()).unwrap(),
            "The current thread must have a looper!"
        );
    }
    e.configure_queue_mode(
        QueueBuild::Combined {
            force_legacy: Some(true),
            force_concurrent: None,
            robolectric_present: None,
        },
        None,
    )
    .unwrap();
    e.prepare_main_looper().unwrap();
    for name in ["getInstance", "getSfInstance", "getInstance"] {
        assert!(
            matches!(call(&mut e,name),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("frame timing"))
        );
        assert_eq!(
            call(&mut e, "getMainThreadInstance").unwrap(),
            Returned::Reference(0)
        );
    }
}
