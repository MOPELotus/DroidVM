//! A single synthetic DEX caller constructs an Integer and reads both widths.
use super::*;
use crate::java::{instances::Construction, source::Source, tests::minimal_dex};

fn caller() -> Source {
    let mut bytes = minimal_dex();
    bytes.truncate(228);
    bytes[56..].fill(0);
    // String, type, proto and method tables, followed by one aligned type_list.
    // The boot class is only referenced, never defined in the caller.
    for (table, count, offset) in [(0, 8u32, 112u32), (1, 4, 144), (2, 3, 160), (4, 3, 196)] {
        let pos = 56 + table * 8;
        bytes[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        bytes[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in [
        "<init>",
        "I",
        "J",
        "Ljava/lang/Integer;",
        "V",
        "VI",
        "intValue",
        "longValue",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = bytes.len() as u32;
        bytes[112 + i * 4..116 + i * 4].copy_from_slice(&offset.to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
    }
    // Types I, J, Integer, V. Protos ()I, ()J, (I)V. Type list at 220 contains type 0.
    for (slot, value) in bytes[144..196]
        .chunks_exact_mut(4)
        .zip([1u32, 2, 3, 4, 1, 0, 0, 2, 1, 0, 5, 3, 220])
    {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    // Method 0 = <init>(I)V, 1 = intValue()I, 2 = longValue()J.
    for (slot, (proto, name)) in
        bytes[196..220]
            .chunks_exact_mut(8)
            .zip([(2u16, 0u32), (0, 6), (1, 7)])
    {
        slot[..2].copy_from_slice(&2u16.to_le_bytes());
        slot[2..4].copy_from_slice(&proto.to_le_bytes());
        slot[4..].copy_from_slice(&name.to_le_bytes());
    }
    bytes[220..224].copy_from_slice(&1u32.to_le_bytes());
    let size = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("integer.dex".into(), bytes).unwrap()
}

fn program(value: i32, range: bool) -> Method {
    // 35c passes {v4, v1}, 3rc passes {v16 .. v17} outside the nibble register range.
    let (receiver, arg, direct, pair, virtual_call) = if range {
        (16u16, 17u16, 0x0276, 16, 0x0174)
    } else {
        (4, 1, 0x2070, 0x0014, 0x106e)
    };
    let mut m = method(
        arg.max(receiver) + 1,
        &[
            0x22 | (receiver << 8),
            2, // new-instance
            0x14 | (arg << 8),
            value as u16,
            (value >> 16) as u16,
            direct,
            0,
            pair,
            virtual_call,
            1,
            receiver,
            0x000a, // move-result v0
            virtual_call,
            2,
            receiver,
            0x020b, // move-result-wide v2
            0x000e,
        ],
    );
    m.code.as_mut().unwrap().outgoing = 2;
    m
}

#[test]
fn both_invoke_forms_read_the_constructor_word_and_sign_extend_it_to_long() {
    let source = caller();
    let mut e = crate::Engine::new().unwrap();
    for range in [false, true] {
        for value in [i32::MIN, -65_537, -1, 0, 0x1234_5678, i32::MAX] {
            let m = program(value, range);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert_eq!(f.run_with_engine(Some(&mut e)).unwrap(), Returned::Void);
            assert_eq!(f.get(0).unwrap(), Register::Word(value as u32));
            assert_eq!(f.wide(2).unwrap(), i64::from(value) as u64);
            let Register::Reference(object) = f.get(if range { 16 } else { 4 }).unwrap() else {
                panic!("Integer receiver was overwritten")
            };
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.class, "java/lang/Integer");
            assert_eq!(instance.construction, Construction::Complete);
            for owner in ["java/lang/Object", "java/lang/Number", "java/lang/Integer"] {
                assert!(instance.constructed_owners.contains(owner));
            }
        }
    }
    assert!(e.java_methods.ids.is_empty());
}

#[test]
fn mismatched_move_result_width_fails_at_the_consuming_instruction() {
    let source = caller();
    let mut e = crate::Engine::new().unwrap();
    for range in [false, true] {
        for (pc, wrong) in [(11, 0x000b), (15, 0x020a)] {
            let mut m = program(-2, range);
            m.code.as_mut().unwrap().units[pc] = wrong;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert!(matches!(
                f.run_with_engine(Some(&mut e)),
                Err(Error::InvalidJavaBytecode { pc: at, .. }) if at == pc
            ));
        }
    }
}
