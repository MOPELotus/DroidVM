//! DEX Boolean.valueOf(Z) and booleanValue()Z share the VM's TRUE and FALSE.
use super::*;
use crate::java::{instances::Construction, source::Source, tests::minimal_dex, values::Value};

const BOOLEAN: &str = "java/lang/Boolean";
const DESC: &str = "Ljava/lang/Boolean;";

fn caller() -> Source {
    let mut dex = minimal_dex();
    dex.truncate(188);
    dex[56..].fill(0);
    // Only symbolic boot method references, with no definition of Boolean.
    for (table, count, offset) in [(0, 5u32, 112u32), (1, 2, 132), (2, 2, 140), (4, 2, 164)] {
        let pos = 56 + table * 8;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in ["LZ", DESC, "Z", "booleanValue", "valueOf"]
        .into_iter()
        .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + 4 * i..116 + 4 * i].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    // Type indices 0 = Boolean, 1 = Z. Prototypes (Z)Ljava/lang/Boolean; and ()Z.
    for (slot, word) in dex[132..164]
        .chunks_exact_mut(4)
        .zip([1u32, 2, 0, 0, 180, 2, 1, 0])
    {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    // Both methods have declaring type 0. Method 0 unboxes, method 1 boxes.
    for (slot, (proto, name)) in dex[164..180]
        .chunks_exact_mut(8)
        .zip([(1u16, 3u32), (0, 4)])
    {
        slot[2..4].copy_from_slice(&proto.to_le_bytes());
        slot[4..].copy_from_slice(&name.to_le_bytes());
    }
    dex[180..184].copy_from_slice(&1u32.to_le_bytes());
    dex[184..186].copy_from_slice(&1u16.to_le_bytes());
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("boolean-boxing.dex".into(), dex).unwrap()
}

fn program(value: bool, range: bool) -> Method {
    // Replace the primitive argument with the boxed receiver, including v16 for 3rc.
    let (reg, box_call, unbox_call) = if range {
        (16, 0x0177, 0x0174)
    } else {
        (15, 0x1071, 0x106e)
    };
    let mut m = method(
        reg + 1,
        &[
            0x13 | (reg << 8),
            u16::from(value), // const/16
            box_call,
            1,
            reg,
            0x0c | (reg << 8), // move-result-object
            unbox_call,
            0,
            reg,
            0x000a, // move-result v0
            0x000e,
        ],
    );
    m.code.as_mut().unwrap().outgoing = 1;
    m
}

fn roundtrip(e: &mut crate::Engine, source: &Source, value: bool, range: bool) -> u64 {
    let m = program(value, range);
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(source));
    assert_eq!(f.run_with_engine(Some(e)).unwrap(), Returned::Void);
    assert_eq!(f.get(0).unwrap(), Register::Word(u32::from(value)));
    let Register::Reference(id) = f.get(if range { 16 } else { 15 }).unwrap() else {
        panic!("missing boxed Boolean");
    };
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.class, BOOLEAN);
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(
        instance.fields[&(BOOLEAN.into(), "value".into(), "Z".into())],
        Value::Boolean(value)
    );
    let name = if value { "TRUE" } else { "FALSE" };
    assert_eq!(
        e.java_methods.classes[BOOLEAN].fields[&(name.into(), DESC.into())],
        Value::Reference(id)
    );
    id
}

#[test]
fn both_dex_call_encodings_reuse_the_canonical_boolean_objects() {
    let mut e = crate::Engine::new().unwrap();
    let source = caller();
    let yes = roundtrip(&mut e, &source, true, false);
    let no = roundtrip(&mut e, &source, false, true);
    assert_ne!(yes, no);
    for range in [true, false, true] {
        assert_eq!(roundtrip(&mut e, &source, true, range), yes);
        assert_eq!(roundtrip(&mut e, &source, false, range), no);
    }
    assert!(e.java_methods.ids.is_empty());
}

#[test]
fn boxed_and_unboxed_boolean_results_require_distinct_move_kinds() {
    let mut e = crate::Engine::new().unwrap();
    let source = caller();
    for range in [false, true] {
        for (pc, wrong_kind) in [(5, 0x000a), (9, 0x000c)] {
            let mut m = program(false, range);
            m.code.as_mut().unwrap().units[pc] = wrong_kind;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert!(matches!(
                f.run_with_engine(Some(&mut e)),
                Err(Error::InvalidJavaBytecode { pc: actual, .. }) if actual == pc
            ));
        }
    }
}
