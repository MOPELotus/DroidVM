use super::{append, length, to_string};
use crate::{
    java::{arrays, constructors, instances, values::Value},
    strings, Engine,
};
use droidvm_apk::dex::MemberReference;

fn builder(e: &mut Engine) -> u64 {
    let ctor = MemberReference {
        owner: "Ljava/lang/StringBuilder;".into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    let id = instances::allocate(e, "java/lang/StringBuilder", &ctor.owner).unwrap();
    assert!(constructors::invoke(e, &ctor, id).unwrap());
    id
}

fn buffer(e: &Engine, id: u64, coder: i8) -> &[u8] {
    let fields = &e.java_instances.values[&id].fields;
    let field = |name: &str, ty: &str| {
        &fields[&(
            "java/lang/AbstractStringBuilder".into(),
            name.into(),
            ty.into(),
        )]
    };
    assert_eq!(field("coder", "B"), &Value::Byte(coder));
    let Value::Reference(array) = field("value", "[B") else {
        panic!("missing builder byte array")
    };
    arrays::primitive_bytes(e, *array).unwrap()
}

#[test]
fn empty_uses_the_literal_and_ascii_grows_only_past_sixteen() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let empty = e.intern_utf16_string(&[]).unwrap();
    assert_eq!(length(&e, id).unwrap(), 0);
    assert_eq!(to_string(&mut e, id).unwrap(), empty);

    let text = "0123456789abcdef";
    let input = e.new_string(text).unwrap();
    assert_eq!(append(&mut e, id, input).unwrap(), id);
    assert_eq!(length(&e, id).unwrap(), 16);
    assert_eq!(buffer(&e, id, 0), text.as_bytes());
    let snapshot = to_string(&mut e, id).unwrap();
    assert_ne!(snapshot, input);
    assert_ne!(snapshot, to_string(&mut e, id).unwrap());

    let suffix = e.new_string("!").unwrap();
    assert_eq!(append(&mut e, id, suffix).unwrap(), id);
    assert_eq!(length(&e, id).unwrap(), 17);
    let bytes = buffer(&e, id, 0);
    assert_eq!(bytes.len(), 34);
    assert_eq!(&bytes[..17], b"0123456789abcdef!");
    let grown = to_string(&mut e, id).unwrap();
    assert_ne!(grown, snapshot);
    assert_eq!(
        strings::contents(&e, snapshot).unwrap().as_ref(),
        text.encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(
        strings::contents(&e, grown).unwrap().as_ref(),
        "0123456789abcdef!".encode_utf16().collect::<Vec<_>>()
    );
}

#[test]
fn nul_and_accented_latin_each_widen_existing_ascii_to_utf16() {
    let mut e = Engine::new().unwrap();
    for unit in [0, 0x00e9] {
        let id = builder(&mut e);
        let prefix = e.new_string("A").unwrap();
        append(&mut e, id, prefix).unwrap();
        let before = to_string(&mut e, id).unwrap();
        let suffix = e.new_utf16_string(&[unit]).unwrap();
        assert_eq!(append(&mut e, id, suffix).unwrap(), id);
        assert_eq!(length(&e, id).unwrap(), 2);
        let bytes = buffer(&e, id, 1);
        assert_eq!(bytes.len(), 32);
        assert_eq!(&bytes[..4], &[b'A', 0, unit as u8, 0]);
        let after = to_string(&mut e, id).unwrap();
        assert_ne!(before, after);
        assert_eq!(strings::contents(&e, before).unwrap().as_ref(), &[0x41]);
        assert_eq!(
            strings::contents(&e, after).unwrap().as_ref(),
            &[0x41, unit]
        );
    }
}

#[test]
fn unpaired_surrogates_survive_and_null_appends_four_code_units() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let units = [0xd800, 0x2d, 0xdc00];
    let text = e.new_utf16_string(&units).unwrap();
    assert_eq!(append(&mut e, id, text).unwrap(), id);
    assert_eq!(length(&e, id).unwrap(), units.len());
    let before = to_string(&mut e, id).unwrap();
    assert_eq!(append(&mut e, id, 0).unwrap(), id);
    assert_eq!(length(&e, id).unwrap(), units.len() + 4);
    let after = to_string(&mut e, id).unwrap();
    assert_eq!(strings::contents(&e, before).unwrap().as_ref(), &units);
    let mut expected = units.to_vec();
    expected.extend("null".encode_utf16());
    assert_eq!(strings::contents(&e, after).unwrap().as_ref(), expected);
}

#[test]
fn decimal_append_preserves_coder_and_grows_in_code_units() {
    for (prefix, coder) in [("", 0), ("中", 1)] {
        let mut e = Engine::new().unwrap();
        let id = builder(&mut e);
        let first = e.new_string(prefix).unwrap();
        append(&mut e, id, first).unwrap();
        let mut expected = prefix.to_owned();
        for n in [0, -1, 9, 10, -99, 100, 10000, i32::MIN, i32::MAX] {
            assert_eq!(super::append_int(&mut e, id, n).unwrap(), id);
            expected.push_str(&n.to_string());
            let bytes = buffer(&e, id, coder);
            let want = if coder == 0 {
                expected.as_bytes().to_vec()
            } else {
                expected.encode_utf16().flat_map(u16::to_le_bytes).collect()
            };
            assert!(bytes.starts_with(&want));
            assert_eq!(length(&e, id).unwrap(), expected.encode_utf16().count());
        }
        assert_eq!(
            e.java_methods.classes["java/lang/Integer$IntegerCache"].state,
            crate::java::classes::State::Uninitialized
        );
    }
}

#[test]
fn wide_decimal_boundary_values_grow_utf16_buffer() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let prefix = e.new_string("中").unwrap();
    append(&mut e, id, prefix).unwrap();
    let mut text = String::from("中");
    for n in [i64::MIN, -100, 0, 100, i64::MAX] {
        assert_eq!(super::append_long(&mut e, id, n).unwrap(), id);
        text.push_str(&n.to_string());
        assert_eq!(length(&e, id).unwrap(), text.encode_utf16().count());
        let expected: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(buffer(&e, id, 1).starts_with(&expected));
    }
}

#[test]
fn char_append_grows_then_inflates_without_losing_latin1_or_surrogates() {
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let mut expected = vec![];
    for unit in [0, 0xff].into_iter().cycle().take(16) {
        assert_eq!(super::append_char(&mut e, id, unit).unwrap(), id);
        expected.push(unit);
    }
    assert_eq!(buffer(&e, id, 0).len(), 16);
    let first = to_string(&mut e, id).unwrap();
    assert_eq!(strings::contents(&e, first).unwrap().as_ref(), expected);
    for unit in [0x100, 0xd800, 0x61, 0xdc00] {
        super::append_char(&mut e, id, unit).unwrap();
        expected.push(unit);
    }
    assert_eq!(buffer(&e, id, 1).len(), 68);
    let text = to_string(&mut e, id).unwrap();
    assert_eq!(strings::contents(&e, text).unwrap().as_ref(), expected);
}

#[test]
fn reverse_keeps_surrogate_pairs_and_leaves_unpaired_ones_intact() {
    // Android 16 AbstractStringBuilder.java:1527-1543 and
    // StringUTF16.java:1615-1647. A naive code-unit reversal splits emoji, so
    // every reversed low+high pair has to be repaired in place.
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);

    // Latin-1 coder: plain byte reversal, spare capacity untouched.
    let ascii = e.new_string("alpha").unwrap();
    assert_eq!(append(&mut e, id, ascii).unwrap(), id);
    assert_eq!(super::reverse(&mut e, id).unwrap(), id);
    let text = to_string(&mut e, id).unwrap();
    assert_eq!(
        strings::contents(&e, text).unwrap().as_ref(),
        "ahpla".encode_utf16().collect::<Vec<_>>()
    );
    assert_eq!(length(&e, id).unwrap(), 5);

    // UTF-16 coder: the pair must survive the reversal.
    let id = builder(&mut e);
    let mixed = e.new_string("A\u{1f600}B").unwrap();
    assert_eq!(append(&mut e, id, mixed).unwrap(), id);
    let before = buffer(&e, id, 1).to_vec();
    assert_eq!(super::reverse(&mut e, id).unwrap(), id);
    let text = to_string(&mut e, id).unwrap();
    assert_eq!(
        strings::contents(&e, text).unwrap().as_ref(),
        "B\u{1f600}A".encode_utf16().collect::<Vec<_>>()
    );
    // The backing array identity and the spare bytes stay as they were.
    let after = buffer(&e, id, 1);
    assert_eq!(after.len(), before.len());
    assert_eq!(&after[8..], &before[8..]);
    assert_eq!(length(&e, id).unwrap(), 4);

    // Reversing twice restores a valid sequence.
    super::reverse(&mut e, id).unwrap();
    let text = to_string(&mut e, id).unwrap();
    assert_eq!(
        strings::contents(&e, text).unwrap().as_ref(),
        "A\u{1f600}B".encode_utf16().collect::<Vec<_>>()
    );
}

#[test]
fn reverse_handles_empty_single_and_unpaired_surrogates() {
    let mut e = Engine::new().unwrap();
    let empty = builder(&mut e);
    assert_eq!(super::reverse(&mut e, empty).unwrap(), empty);
    assert_eq!(length(&e, empty).unwrap(), 0);

    let single = builder(&mut e);
    let one = e.new_string("A").unwrap();
    append(&mut e, single, one).unwrap();
    assert_eq!(super::reverse(&mut e, single).unwrap(), single);
    let text = to_string(&mut e, single).unwrap();
    assert_eq!(
        strings::contents(&e, text).unwrap().as_ref(),
        "A".encode_utf16().collect::<Vec<_>>()
    );

    // A reversal may turn an unpaired low+high pair into a valid one, and a
    // lone surrogate must not be replaced or dropped.
    for (input, expected) in [
        (vec![0xdc00_u16, 0xd800], vec![0xd800_u16, 0xdc00]),
        (vec![0x0041, 0xd800, 0x0042], vec![0x0042, 0xd800, 0x0041]),
        (vec![0x0041, 0xdc00, 0x0042], vec![0x0042, 0xdc00, 0x0041]),
        (vec![0xd800, 0xdc00], vec![0xd800, 0xdc00]),
        (vec![0xd800, 0xd801], vec![0xd801, 0xd800]),
    ] {
        let id = builder(&mut e);
        let units = e.intern_utf16_string(&input).unwrap();
        append(&mut e, id, units).unwrap();
        assert_eq!(super::reverse(&mut e, id).unwrap(), id);
        let text = to_string(&mut e, id).unwrap();
        assert_eq!(
            strings::contents(&e, text).unwrap().as_ref(),
            expected.as_slice(),
            "input {input:04x?}"
        );
    }
}

// Fixed oracle: Zulu 21.0.11+10-LTS, UTF-16 code units, including lone surrogates.
#[test]
fn jdk21_reverse_utf16_and_engine_to_string() {
    let mut e = Engine::new().unwrap();
    let vectors: &[(&[u16], &[u16])] = &[
        (&[], &[]),
        (&[0x0041], &[0x0041]),
        (&[0x0041, 0x0042], &[0x0042, 0x0041]),
        (&[0x0041, 0x0042, 0x0043], &[0x0043, 0x0042, 0x0041]),
        (
            &[0x0041, 0x0042, 0x0043, 0x0044],
            &[0x0044, 0x0043, 0x0042, 0x0041],
        ),
        (
            &[0x0071, 0x0069, 0x006d, 0x0065, 0x0069],
            &[0x0069, 0x0065, 0x006d, 0x0069, 0x0071],
        ),
        (
            &[0x4e2d, 0x6587, 0x0041, 0x0042, 0x0043],
            &[0x0043, 0x0042, 0x0041, 0x6587, 0x4e2d],
        ),
        (
            &[0x0041, 0xd83d, 0xde00, 0x0042],
            &[0x0042, 0xd83d, 0xde00, 0x0041],
        ),
        (&[0xd83d, 0xde00], &[0xd83d, 0xde00]),
        (
            &[0xd83d, 0xde00, 0xd83d, 0xde80],
            &[0xd83d, 0xde80, 0xd83d, 0xde00],
        ),
        (
            &[0x4e2d, 0xd83d, 0xde00, 0x6587, 0xd83d, 0xde80, 0x0041],
            &[0x0041, 0xd83d, 0xde80, 0x6587, 0xd83d, 0xde00, 0x4e2d],
        ),
        (&[0x0041, 0x0000, 0x0042], &[0x0042, 0x0000, 0x0041]),
        (&[0xdc00, 0xd800], &[0xd800, 0xdc00]),
        (&[0x0041, 0xd800, 0x0042], &[0x0042, 0xd800, 0x0041]),
        (&[0x0041, 0xdc00, 0x0042], &[0x0042, 0xdc00, 0x0041]),
        (&[0xd800, 0xd801], &[0xd801, 0xd800]),
        (&[0xdc00, 0xdc01], &[0xdc01, 0xdc00]),
        (
            &[0xd800, 0xdc00, 0xd801, 0xdc01],
            &[0xd801, 0xdc01, 0xd800, 0xdc00],
        ),
        (&[0xd800, 0xdc00, 0xdc01], &[0xdc01, 0xd800, 0xdc00]),
    ];
    for &(input, expected) in vectors {
        let mut bytes: Vec<u8> = input.iter().flat_map(|u| u.to_le_bytes()).collect();
        super::reverse_utf16(&mut bytes);
        assert_eq!(
            bytes,
            expected
                .iter()
                .flat_map(|u| u.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let id = builder(&mut e);
        let text = e.intern_utf16_string(input).unwrap();
        append(&mut e, id, text).unwrap();
        assert_eq!(super::reverse(&mut e, id).unwrap(), id);
        let out = to_string(&mut e, id).unwrap();
        assert_eq!(strings::contents(&e, out).unwrap().as_ref(), expected);
    }
}

#[test]
fn insertion_grows_and_widens_before_shifting_and_deletion_removes_one_unit() {
    use super::{delete_char_at, insert, last_index_of};
    let mut e = Engine::new().unwrap();
    let id = builder(&mut e);
    let initial = e.new_string("abababababababab").unwrap();
    append(&mut e, id, initial).unwrap();
    let overlapping = e.new_string("abab").unwrap();
    assert_eq!(last_index_of(&mut e, id, overlapping).unwrap(), 12);
    let pair = e.new_utf16_string(&[0xd83d, 0xde42]).unwrap();
    assert_eq!(insert(&mut e, id, 1, pair).unwrap(), id);
    assert_eq!(buffer(&e, id, 1).len(), 68);
    assert_eq!(last_index_of(&mut e, id, pair).unwrap(), 1);
    assert_eq!(last_index_of(&mut e, id, overlapping).unwrap(), 14);
    assert_eq!(delete_char_at(&mut e, id, 1).unwrap(), id);
    assert_eq!(last_index_of(&mut e, id, pair).unwrap(), -1);
    let mut expected = "abababababababab".encode_utf16().collect::<Vec<_>>();
    expected.insert(1, 0xde42);
    let snapshot = to_string(&mut e, id).unwrap();
    assert_eq!(&*strings::contents(&e, snapshot).unwrap(), expected);
    let empty = e.new_string("").unwrap();
    assert_eq!(insert(&mut e, id, 0, empty).unwrap(), id);
    assert_eq!(last_index_of(&mut e, id, empty).unwrap(), 17);
}
