use super::*;
use crate::java::{arrays, instances};
use crate::{strings, Engine};
use Register::{Reference as R, Word as W};

fn bytes(e: &mut Engine, data: &[u8]) -> u64 {
    let id = arrays::allocate(e, "Example", "[B", data.len() as i32).unwrap();
    for (i, b) in data.iter().enumerate() {
        arrays::put_element(e, id, i as i32, "[B", &[*b]).unwrap();
    }
    id
}
fn make(e: &mut Engine, d: &str, a: &[Register]) -> u64 {
    jni_new::construct_string(e, d, a).unwrap()
}
#[test]
fn factory_preserves_high_bytes_and_utf16_and_distinct_identity() {
    let mut e = Engine::new().unwrap();
    let b = bytes(&mut e, &[0, 0x41, 0x7f, 0x80, 0xff]);
    for (high, expected) in [
        (0, vec![0, 0x41, 0x7f, 0x80, 0xff]),
        (0x12, vec![0x1200, 0x1241, 0x127f, 0x1280, 0x12ff]),
        (0x1234, vec![0x3400, 0x3441, 0x347f, 0x3480, 0x34ff]),
    ] {
        let id = make(&mut e, "([BIII)V", &[R(b), W(high), W(0), W(5)]);
        assert_eq!(&*strings::contents(&e, id).unwrap(), expected);
    }
    let b = bytes(&mut e, &[0xe4, 0xb8, 0xad, 0xff]);
    let id = make(&mut e, "([B)V", &[R(b)]);
    assert_eq!(&*strings::contents(&e, id).unwrap(), [0x4e2d, 0xfffd]);
    let copy = make(&mut e, "(Ljava/lang/String;)V", &[R(id)]);
    assert_ne!(id, copy);
    assert_eq!(
        strings::contents(&e, id).unwrap(),
        strings::contents(&e, copy).unwrap()
    );
    let c = arrays::from_chars(&mut e, "Example", &[0, 0xd800, 0xd83d, 0xde00]).unwrap();
    let id = make(&mut e, "([C)V", &[R(c)]);
    assert_eq!(
        &*strings::contents(&e, id).unwrap(),
        [0, 0xd800, 0xd83d, 0xde00]
    );
    let id = make(&mut e, "([BII)V", &[R(b), W(4), W(0)]);
    assert!(strings::contents(&e, id).unwrap().is_empty());
    let empty = make(&mut e, "()V", &[]);
    assert_ne!(empty, id);
}
#[test]
fn factory_bounds_throw_exact_subclass_and_reject_unmodeled_shapes() {
    let mut e = Engine::new().unwrap();
    let b = bytes(&mut e, b"abc");
    for (off, n) in [(u32::MAX, 1), (0, u32::MAX), (4, 0), (i32::MAX as u32, 100)] {
        let err = jni_new::construct_string(&mut e, "([BII)V", &[R(b), W(off), W(n)]).unwrap_err();
        let Error::UncaughtJavaException { object } = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/StringIndexOutOfBoundsException"
        );
    }
    for d in [
        "(II)V",
        "([BB)V",
        "(II[C)V",
        "(Ljava/lang/StringBuffer;)V",
        "([BLjava/nio/charset/Charset;)V",
        "([BIILjava/nio/charset/Charset;)V",
    ] {
        assert!(jni_new::construct_string(&mut e, d, &[]).is_err());
    }
    assert!(jni_new::construct_string(&mut e, "([B)V", &[W(b as u32)]).is_err());
    let err = jni_new::construct_string(&mut e, "([B)V", &[R(0)]).unwrap_err();
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
}
#[test]
fn pending_identity_and_alias_replacement_are_typed() {
    let mut e = Engine::new().unwrap();
    let old = instances::allocate(&mut e, "Example", "Ljava/lang/String;").unwrap();
    assert!(e.strings.pending_construction.remove(&old));
    assert!(!e.strings.pending_construction.remove(&old));
    let new = make(&mut e, "()V", &[]);
    let m = method(4, &[0x0e]);
    let mut f = frame(&m);
    f.registers = vec![R(old), R(old), R(old), W(old as u32)];
    f.replace_string_aliases(old, new);
    assert_eq!(f.registers, vec![R(new), R(new), R(new), W(old as u32)]);
    let literal = strings::intern_units(&mut e, &[]).unwrap();
    assert!(!e.strings.pending_construction.contains(&literal));
    assert!(!e.strings.pending_construction.contains(&new));
    let native =
        instances::allocate_native_argument(&mut e, "Example", "Ljava/lang/String;").unwrap();
    assert!(!e.strings.pending_construction.contains(&native));
}

use crate::java::{source::Source, tests::minimal_dex};
fn caller(with_string: bool) -> Source {
    let mut dex = minimal_dex();
    dex.truncate(224);
    dex[56..].fill(0);
    // The caller only imports these methods. It defines no boot classes.
    for (slot, value) in dex[56..96].chunks_exact_mut(4).zip([
        8_u32, 112, // strings
        3, 144, // types
        3, 156, // prototypes
        0, 0, // fields
        3, 192, // methods
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "L",
        "LL",
        "Ljava/lang/String;",
        "Ljava/lang/StringBuilder;",
        "V",
        "append",
        "toString",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + i * 4..116 + i * 4].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    for (slot, value) in dex[144..224].chunks_exact_mut(4).zip([
        3_u32,
        4,
        5, // String, StringBuilder, void
        1,
        0,
        0, // ()String
        2,
        1,
        216, // (String)StringBuilder
        5,
        2,
        0, // ()V
        0x0002_0000,
        0, // method@0: StringBuilder.<init>
        0x0001_0001,
        6, // method@1: StringBuilder.append
        1,
        7, // method@2: StringBuilder.toString
        1,
        0, // type_list: one String argument and padding
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    if with_string {
        // Use a distinct shorty for (String)V and share the existing
        // one-String parameter type list with append.
        let off = dex.len() as u32;
        dex.extend_from_slice(b"\x02VL\0");
        let table = dex.len().next_multiple_of(4);
        dex.resize(table, 0);
        dex.extend_from_within(112..144);
        dex.extend_from_slice(&off.to_le_bytes());
        dex[56..60].copy_from_slice(&9_u32.to_le_bytes());
        dex[60..64].copy_from_slice(&(table as u32).to_le_bytes());
        dex[180..184].copy_from_slice(&8_u32.to_le_bytes());
        dex[188..192].copy_from_slice(&216_u32.to_le_bytes());
    }
    let len = dex.len() as u32;
    dex[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("builder.dex".into(), dex).unwrap()
}

#[test]
fn dex_packed_and_range_replace_all_aliases_and_return_void() {
    let source = caller(true);
    let mut e = Engine::new().unwrap();
    let input = e
        .new_utf16_string(&[0, 0x4e2d, 0xd83d, 0xde00, 0xd800])
        .unwrap();
    for range in [false, true] {
        let invoke = if range { 0x0276 } else { 0x2070 };
        let operands = if range { 2 } else { 0x31 };
        let mut m = method(5, &[0x0022, 0, 0x0107, 0x1207, invoke, 0, operands, 0x0e]);
        m.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.registers[2] = R(input);
        f.registers[3] = R(input);
        f.run_with_engine(Some(&mut e)).unwrap();
        assert_eq!(f.registers[0], f.registers[1]);
        let R(id) = f.registers[0] else { panic!() };
        assert_ne!(id, input);
        assert_eq!(
            strings::contents(&e, id).unwrap(),
            strings::contents(&e, input).unwrap()
        );
        assert!(f.pending_result.is_none());
        assert!(e.strings.pending_construction.is_empty());
    }
}

#[test]
fn dex_failure_keeps_aliases_retires_placeholder_and_rejects_completed_receivers() {
    let source = caller(true);
    let mut e = Engine::new().unwrap();
    let old = instances::allocate(&mut e, "Example", "Ljava/lang/String;").unwrap();
    let mut m = method(4, &[0x2070, 0, 0x31, 0x0e]);
    m.code.as_mut().unwrap().outgoing = 2;
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(&source));
    f.registers = vec![R(old), R(old), R(old), R(0)];
    assert!(matches!(
        f.invoke_direct(&mut e, 0x2070),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert_eq!(f.registers, vec![R(old), R(old), R(old), R(0)]);
    assert!(!strings::is_string(&e, old));
    assert!(!e.strings.pending_construction.contains(&old));
    assert!(f.invoke_direct(&mut e, 0x2070).is_err());
    let completed = make(&mut e, "()V", &[]);
    let interned = strings::intern_units(&mut e, &[]).unwrap();
    for id in [completed, interned, 0, u64::MAX] {
        f.registers[1] = R(id);
        assert!(f.invoke_direct(&mut e, 0x2070).is_err());
    }
}
#[test]
fn code_points_raise_argument_exception_and_encode_supplementary_units() {
    let mut e = Engine::new().unwrap();
    for (point, valid) in [(0x0001_f600_u32, true), (0x0011_0000, false)] {
        let id = arrays::allocate(&mut e, "Example", "[I", 1).unwrap();
        arrays::put_element(&mut e, id, 0, "[I", &point.to_le_bytes()).unwrap();
        let result = jni_new::construct_string(&mut e, "([III)V", &[R(id), W(0), W(1)]);
        if valid {
            assert_eq!(
                &*strings::contents(&e, result.unwrap()).unwrap(),
                [0xd83d, 0xde00]
            );
        } else {
            let Error::UncaughtJavaException { object } = result.unwrap_err() else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/IllegalArgumentException"
            );
        }
    }
}
