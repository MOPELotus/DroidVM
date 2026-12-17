use super::*;
use crate::java::{arrays, bytecode::file_jni_tests::call, types, values::Value};
use crate::{jni, Engine};

#[test]
fn character_initializes_type_and_direction_table_once() {
    let mut e = Engine::new().unwrap();
    let owner = "java/lang/Character";
    crate::java::classes::initialize_engine(&mut e, owner, 1).unwrap();
    let primitive = types::resolve(&mut e, owner, "C").unwrap();
    let fields = &e.java_methods.classes[owner].fields;
    assert_eq!(
        fields[&("TYPE".into(), "Ljava/lang/Class;".into())],
        Value::Reference(primitive)
    );
    assert_eq!(
        fields[&("MAX_VALUE".into(), "C".into())],
        Value::Char(u16::MAX)
    );
    assert_eq!(
        fields[&("DIRECTIONALITY_UNDEFINED".into(), "B".into())],
        Value::Byte(-1)
    );
    let key = ("DIRECTIONALITY".into(), "[B".into());
    let Value::Reference(id) = fields[&key] else {
        panic!()
    };
    assert_eq!(
        arrays::primitive_bytes(&e, id).unwrap(),
        [0, 1, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 2, 16, 17, 18, 8, 9]
    );
    crate::java::classes::initialize_engine(&mut e, owner, 1).unwrap();
    assert_eq!(
        e.java_methods.classes[owner].fields[&key],
        Value::Reference(id)
    );
}

#[test]
fn android_bmp_space_and_whitespace_differ_on_controls_and_nonbreaking_spaces() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class("java/lang/Character").unwrap();
    let mirror = call(&mut e, 21, &[class]);
    for name in ["isSpaceChar", "isWhitespace"] {
        let bytes = format!("{name}\0(C)Z\0");
        let addr = e.alloc_data(bytes.len() as u64, 8).unwrap();
        e.write(addr, bytes.as_bytes()).unwrap();
        let method = call(&mut e, 113, &[mirror, addr, addr + name.len() as u64 + 1]);
        assert_ne!(method, 0);
        let source = bootstrap_method_source("Ljava/lang/Character;", name, "Z", "ZC");
        for opcode in [0x1071, 0x0177] {
            let mut m = ordinary("(C)Z", 1, 1, &[opcode, 0, 0, 0x000a, 0x000f]);
            m.code.as_mut().unwrap().outgoing = 1;
            for (unit, expected) in [
                (9, name == "isWhitespace"),
                (0x1c, name == "isWhitespace"),
                (0x20, true),
                (0xa0, name == "isSpaceChar"),
                (0x1680, true),
                (0x180e, true),
                (0x2007, name == "isSpaceChar"),
                (0x200b, false),
                (0x202f, name == "isSpaceChar"),
                (0x3000, true),
                (0xd800, false),
            ] {
                let dex = execute_static(
                    "java/lang/Object",
                    &m,
                    Some(&source),
                    &[Register::Word(unit)],
                    Some(&mut e),
                )
                .unwrap();
                assert_eq!(dex, Returned::Word(u32::from(expected)));
                assert_eq!(
                    call(&mut e, 117, &[mirror, method, u64::from(unit)]),
                    u64::from(expected)
                );
            }
        }
    }
}
