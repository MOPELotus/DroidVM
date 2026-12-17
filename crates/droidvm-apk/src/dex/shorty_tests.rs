//! Local `proto_id` fixtures for ART's `CheckShortyDescriptorMatch` rules.
use super::{ApkError, Dex};

fn prototype(shorty: &str, result: &str, parameters: &[&str]) -> Result<String, ApkError> {
    // string[0] is the shorty. type[0] is the result, followed by parameters.
    let types = 1 + parameters.len();
    let type_ids = 4 * (types + 1);
    let proto = type_ids + 4 * types;
    let mut bytes = vec![0; proto + 12];
    if !parameters.is_empty() {
        let list = bytes.len() as u32;
        bytes[proto + 8..proto + 12].copy_from_slice(&list.to_le_bytes());
        bytes.extend_from_slice(&(parameters.len() as u32).to_le_bytes());
        for index in 1..types {
            bytes.extend_from_slice(&(index as u16).to_le_bytes());
        }
    }
    for (index, text) in [shorty, result]
        .into_iter()
        .chain(parameters.iter().copied())
        .enumerate()
    {
        assert!(text.is_ascii() && text.len() < 128);
        let offset = bytes.len() as u32;
        bytes[index * 4..index * 4 + 4].copy_from_slice(&offset.to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
        if index > 0 {
            let at = type_ids + (index - 1) * 4;
            bytes[at..at + 4].copy_from_slice(&(index as u32).to_le_bytes());
        }
    }
    let mut tables = [(0, 0); 6];
    tables[0] = (types + 1, 0);
    tables[1] = (types, type_ids);
    tables[2] = (1, proto);
    Dex {
        bytes: &bytes,
        tables,
    }
    .prototype(0)
}

#[test]
fn shorty_requires_one_result_and_one_character_per_parameter() {
    assert_eq!(prototype("V", "V", &[]).unwrap(), "()V");
    assert!(prototype("", "V", &[]).is_err());
    assert!(prototype("VI", "V", &[]).is_err());
    assert!(prototype("V", "V", &["I"]).is_err());
    assert!(prototype("VII", "V", &["I"]).is_err());
    assert!(prototype("IV", "I", &["V"]).is_err());
}

#[test]
fn primitive_descriptors_match_exactly_in_declaration_order() {
    let parameters = ["B", "C", "D", "F", "I", "J", "S", "Z"];
    assert_eq!(
        prototype("VBCDFIJSZ", "V", &parameters).unwrap(),
        "(BCDFIJSZ)V"
    );
    assert!(prototype("VCBDFIJSZ", "V", &parameters).is_err());
    assert!(prototype("I", "J", &[]).is_err());
    assert!(prototype("I", "II", &[]).is_err());
    assert!(prototype("VI", "V", &["II"]).is_err());
    assert!(prototype("Q", "Q", &[]).is_err());
}

#[test]
fn arrays_and_objects_share_the_reference_shorty() {
    let parameters = ["LFoo;", "[I", "[[LBar;"];
    assert_eq!(
        prototype("LLLL", "[B", &parameters).unwrap(),
        "(LFoo;[I[[LBar;)[B"
    );
    assert_eq!(prototype("L", "LFoo;", &[]).unwrap(), "()LFoo;");
    assert!(prototype("L", "I", &[]).is_err());
    assert!(prototype("VI", "V", &["[I"]).is_err());
    assert!(prototype("V[", "V", &["[I"]).is_err());
}
