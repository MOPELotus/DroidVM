//! Exercise both DEX call encodings against the same Android 16 boxing cache.
use super::*;
use crate::java::{instances::Construction, source::Source, tests::minimal_dex};

fn caller() -> Source {
    boxing_source(["I", "LI", "Ljava/lang/Integer;", "intValue", "valueOf"])
}
fn boxing_source(strings: [&str; 5]) -> Source {
    let mut dex = minimal_dex();
    dex.truncate(188);
    dex[56..].fill(0);
    // External boot methods only. No caller-defined wrapper class or method body.
    for (table, count, offset) in [(0, 5u32, 112u32), (1, 2, 132), (2, 2, 140), (4, 2, 164)] {
        let pos = 56 + table * 8;
        dex[pos..pos + 4].copy_from_slice(&count.to_le_bytes());
        dex[pos + 4..pos + 8].copy_from_slice(&offset.to_le_bytes());
    }
    for (i, text) in strings.into_iter().enumerate() {
        let offset = dex.len() as u32;
        dex[112 + i * 4..116 + i * 4].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    // Primitive and wrapper type IDs for unboxing and boxing.
    for (slot, value) in dex[132..164]
        .chunks_exact_mut(4)
        .zip([0u32, 2, 0, 0, 0, 1, 1, 180])
    {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    // Method 0 unboxes, method 1 is valueOf. Both refer to type 1.
    for (slot, (proto, name)) in dex[164..180]
        .chunks_exact_mut(8)
        .zip([(0u16, 3u32), (1, 4)])
    {
        slot[..2].copy_from_slice(&1u16.to_le_bytes());
        slot[2..4].copy_from_slice(&proto.to_le_bytes());
        slot[4..].copy_from_slice(&name.to_le_bytes());
    }
    dex[180..184].copy_from_slice(&1u32.to_le_bytes()); // one parameter, type 0
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    Source::from_bytes("boxing.dex".into(), dex).unwrap()
}

fn program(value: i32, range: bool) -> Method {
    // Reuse the input register as the boxed receiver. A range can address v16.
    let (reg, box_call, unbox_call) = if range {
        (16, 0x0177, 0x0174)
    } else {
        (15, 0x1071, 0x106e)
    };
    let mut m = method(
        reg + 1,
        &[
            0x14 | reg << 8,
            value as u16,
            (value >> 16) as u16,
            box_call,
            1,
            reg,
            0x0c | reg << 8, // move-result-object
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

fn roundtrip(e: &mut crate::Engine, source: &Source, value: i32, range: bool) -> u64 {
    let m = program(value, range);
    let mut f = frame(&m);
    f.source = Some(SourceRef::Borrowed(source));
    assert_eq!(f.run_with_engine(Some(e)).unwrap(), Returned::Void);
    assert_eq!(f.get(0).unwrap(), Register::Word(value as u32));
    let Register::Reference(object) = f.get(if range { 16 } else { 15 }).unwrap() else {
        panic!("move-result-object lost the boxed receiver")
    };
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, "java/lang/Integer");
    assert_eq!(instance.construction, Construction::Complete);
    object
}

#[test]
fn cached_values_reuse_identity_across_call_forms_and_distinct_values_stay_distinct() {
    let mut e = crate::Engine::new().unwrap();
    let source = caller();
    let mut seen = std::collections::HashSet::new();
    for value in -128..=127 {
        let first = roundtrip(&mut e, &source, value, false);
        assert!(seen.insert(first));
        assert_eq!(first, roundtrip(&mut e, &source, value, true));
    }
    assert!(e.java_methods.ids.is_empty());
}

#[test]
fn values_beyond_android_cache_bounds_box_independently_on_every_call() {
    let mut e = crate::Engine::new().unwrap();
    let source = caller();
    let mut seen = std::collections::HashSet::new();
    for value in [-129, 128, i32::MIN, i32::MAX] {
        for range in [true, false, true, false] {
            assert!(seen.insert(roundtrip(&mut e, &source, value, range)));
        }
    }
}

#[test]
fn boxed_result_cannot_be_consumed_as_a_word() {
    let mut e = crate::Engine::new().unwrap();
    let source = caller();
    for range in [false, true] {
        let mut m = program(7, range);
        m.code.as_mut().unwrap().units[6] = 0x000a;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        assert!(matches!(
            f.run_with_engine(Some(&mut e)),
            Err(Error::InvalidJavaBytecode { pc: 6, .. })
        ));
    }
}

#[test]
fn long_value_of_preserves_signed_words_and_initializes_only_on_cache_hit() {
    use crate::java::{
        boxed::{LONG, LONG_ARRAY, LONG_CACHE},
        classes::State,
        values::Value,
    };
    let mut e = crate::Engine::new().unwrap();
    let source = boxing_source(["J", "LJ", "Ljava/lang/Long;", "longValue", "valueOf"]);
    let box_value = |e: &mut crate::Engine, n: i64, range: bool| {
        let (call, args) = if range { (0x0277, 16) } else { (0x2071, 0x10) };
        let mut m = method(18, &[call, 1, args, 0x000c, 0x000e]);
        m.code.as_mut().unwrap().outgoing = 2;
        let mut f = frame(&m);
        f.source = Some(SourceRef::Borrowed(&source));
        f.set_wide(if range { 16 } else { 0 }, n as u64).unwrap();
        assert_eq!(f.run_with_engine(Some(e)).unwrap(), Returned::Void);
        let Register::Reference(id) = f.get(0).unwrap() else {
            panic!("missing boxed long")
        };
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, LONG);
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("java/lang/Number"));
        assert_eq!(
            instance.fields[&(LONG.into(), "value".into(), "J".into())],
            Value::Long(n)
        );
        let call = if range { 0x0174 } else { 0x106e };
        let mut unbox = method(2, &[call, 0, 0, 0x000b, 0x000e]);
        unbox.code.as_mut().unwrap().outgoing = 1;
        let mut f = frame(&unbox);
        f.source = Some(SourceRef::Borrowed(&source));
        f.set(0, Register::Reference(id)).unwrap();
        f.run_with_engine(Some(e)).unwrap();
        assert_eq!(f.wide(0).unwrap(), n as u64);
        id
    };
    for n in [i64::MIN, -129, 128, 0x1_0000_0001, i64::MAX] {
        assert_ne!(box_value(&mut e, n, false), box_value(&mut e, n, true));
        assert_eq!(e.java_methods.classes[LONG].state, State::Initialized);
        assert_eq!(
            e.java_methods.classes[LONG_CACHE].state,
            State::Uninitialized
        );
    }
    let mut seen = std::collections::HashSet::new();
    for n in -128..=127 {
        let id = box_value(&mut e, n, false);
        assert_eq!(box_value(&mut e, n, true), id);
        assert!(seen.insert(id));
    }
    let cache = &e.java_methods.classes[LONG_CACHE];
    assert_eq!(cache.state, State::Initialized);
    assert_eq!(
        cache.fields[&("cache".into(), LONG_ARRAY.into())],
        cache.fields[&("archivedCache".into(), LONG_ARRAY.into())]
    );
}

#[test]
fn double_value_of_allocates_each_time_and_preserves_raw_bits() {
    use crate::java::{boxed::DOUBLE, values::Value};
    let mut e = crate::Engine::new().unwrap();
    let source = boxing_source(["D", "LD", "Ljava/lang/Double;", "doubleValue", "valueOf"]);
    for bits in [0_u64, (-0.0f64).to_bits(), 0x7ff8_0001_0000_0042] {
        let mut previous = None;
        for (call, args, first) in [(0x2071, 0x10, 0), (0x0277, 16, 16)] {
            let mut m = method(18, &[call, 1, args, 0x000c, 0x000e]);
            m.code.as_mut().unwrap().outgoing = 2;
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            f.set_wide(first, bits).unwrap();
            f.run_with_engine(Some(&mut e)).unwrap();
            let Register::Reference(id) = f.get(0).unwrap() else {
                panic!("missing boxed double")
            };
            assert_ne!(previous.replace(id), Some(id));
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.class, DOUBLE);
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(
                instance.fields[&(DOUBLE.into(), "value".into(), "D".into())],
                Value::DoubleBits(bits)
            );
        }
    }
}
