use super::*;
use crate::java::{
    bytecode::file_jni_tests::{call, method as method_id},
    classes,
    values::Value,
};
use crate::{jni, Engine};

#[test]
fn dex_and_jni_access_the_same_enum_fields() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let status = "java/io/File$PathStatus";
    classes::initialize_engine(&mut e, status, 1).unwrap();
    let Value::Reference(id) = e.java_methods.classes[status].fields
        [&("CHECKED".into(), "Ljava/io/File$PathStatus;".into())]
    else {
        panic!()
    };
    let Value::Reference(label) = e.java_instances.values[&id].fields[&(
        "java/lang/Enum".into(),
        "name".into(),
        "Ljava/lang/String;".into(),
    )] else {
        panic!()
    };
    let enum_class = e.intern_class("java/lang/Enum").unwrap();
    let class = call(&mut e, 21, &[enum_class]);
    let receiver = call(&mut e, 21, &[id]);
    let name = method_id(&mut e, class, "name", "()Ljava/lang/String;");
    let ordinal = method_id(&mut e, class, "ordinal", "()I");
    let result = call(&mut e, 34, &[receiver, name]);
    let expected = call(&mut e, 21, &[label]);
    assert_eq!(call(&mut e, 24, &[result, expected]), 1);
    assert_eq!(call(&mut e, 49, &[receiver, ordinal]), 1);
    for (name, desc, shorty, ops, expected) in [
        (
            "name",
            "Ljava/lang/String;",
            "L",
            [0x106e, 0, 0, 0x000c, 0x0011],
            Returned::Reference(label),
        ),
        (
            "ordinal",
            "I",
            "I",
            [0x0174, 0, 0, 0x000a, 0x000f],
            Returned::Word(1),
        ),
    ] {
        let src = bootstrap_method_source("Ljava/lang/Enum;", name, desc, shorty);
        let mut m = ordinary(&format!("(Ljava/lang/Enum;){desc}"), 1, 1, &ops);
        m.code.as_mut().unwrap().outgoing = 1;
        let run = |e: &mut Engine, r| {
            execute_static(
                "java/lang/Object",
                &m,
                Some(&src),
                &[Register::Reference(r)],
                Some(e),
            )
        };
        assert_eq!(run(&mut e, id).unwrap(), expected);
        assert!(matches!(
            run(&mut e, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
