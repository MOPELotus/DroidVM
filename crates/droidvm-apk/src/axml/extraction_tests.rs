use super::{extract_native_libs, pool_tests::pool, ApkError};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const ABSENT: u32 = u32::MAX;
const ID: u32 = 0x0101_04ea;
const FLAG: [u32; 5] = [3, 0, ABSENT, 0x1200_0008, u32::MAX];

fn element(xml: &mut Vec<u32>, name: u32, attrs: &[[u32; 5]]) {
    let count = attrs.len() as u32;
    xml.extend([
        0x0010_0102,
        36 + 20 * count,
        1,
        ABSENT,
        ABSENT,
        name,
        0x0014_0014,
        count,
        0,
    ]);
    xml.extend(attrs.iter().flatten().copied());
}

fn end(xml: &mut Vec<u32>, name: u32) {
    xml.extend([0x0010_0103, 24, 1, ABSENT, ABSENT, name]);
}

fn manifest(map: &[u32], applications: &[&[[u32; 5]]]) -> Vec<u8> {
    named_manifest("extractNativeLibs", map, applications)
}

fn named_manifest(key: &str, map: &[u32], applications: &[&[[u32; 5]]]) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut data = Vec::new();
    for s in [
        key,
        "manifest",
        "application",
        "http://schemas.android.com/apk/res/android",
        "other",
        "allowBackup",
    ] {
        offsets.push(data.len() as u32);
        data.extend([s.len() as u8; 2]);
        data.extend(s.as_bytes());
        data.push(0);
    }
    data.resize(data.len().next_multiple_of(4), 0);
    let mut bytes = vec![3, 0, 8, 0, 0, 0, 0, 0];
    bytes.extend(pool(0x100, &offsets, &data, false));
    let mut xml = Vec::new();
    if !map.is_empty() {
        xml.extend([0x0008_0180, 8 + 4 * map.len() as u32]);
        xml.extend_from_slice(map);
    }
    element(&mut xml, 1, &[]);
    for attrs in applications {
        element(&mut xml, 2, attrs);
        // A child element must never supply the application flag.
        element(&mut xml, 4, &[FLAG]);
        end(&mut xml, 4);
        end(&mut xml, 2);
    }
    end(&mut xml, 1);
    bytes.extend(xml.into_iter().flat_map(u32::to_le_bytes));
    let len = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn from_zip(manifest: &[u8]) -> Result<Option<bool>, ApkError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("AndroidManifest.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(manifest).unwrap();
    let mut archive = ZipArchive::new(zip.finish().unwrap()).unwrap();
    crate::extract_native_libs(&mut archive)
}

#[test]
fn distinguishes_omission_from_explicit_boolean_values() {
    assert_eq!(from_zip(&manifest(&[ID], &[&[]])).unwrap(), None);
    for value in [0, 1, u32::MAX] {
        let mut flag = FLAG;
        flag[4] = value;
        assert_eq!(
            from_zip(&manifest(&[ID], &[&[flag]])).unwrap(),
            Some(value != 0)
        );
    }
}

#[test]
fn rejects_ambiguous_applications_and_attributes() {
    for bytes in [
        manifest(&[ID], &[]),
        manifest(&[ID], &[&[], &[FLAG]]),
        manifest(&[ID], &[&[FLAG, FLAG]]),
        manifest(&[], &[&[FLAG]]),
        manifest(&[ID + 1], &[&[FLAG]]),
    ] {
        assert!(matches!(
            extract_native_libs(&bytes),
            Err(ApkError::Axml(_))
        ));
    }
    for (index, value) in [
        (0, ABSENT),
        (0, 4),
        (1, 4),
        (3, 0x0100_0008),
        (3, 0x1000_0008),
        (3, 0x0300_0008),
    ] {
        let mut flag = FLAG;
        flag[index] = value;
        let bytes = manifest(&[ID, 0, 0, 0, ID], &[&[flag]]);
        assert!(matches!(
            extract_native_libs(&bytes),
            Err(ApkError::Axml(_))
        ));
    }
}

#[test]
fn rejects_mismatched_element_end() {
    let mut bytes = manifest(&[ID], &[&[FLAG]]);
    let last = bytes.len() - 4;
    bytes[last..].copy_from_slice(&2u32.to_le_bytes());
    assert!(matches!(
        extract_native_libs(&bytes),
        Err(ApkError::Axml(_))
    ));
}

#[test]
fn default_storage_flag_requires_its_own_compiled_boolean() {
    let make = |ids: &[u32], attrs: &[[u32; 5]]| {
        named_manifest("defaultToDeviceProtectedStorage", ids, &[attrs])
    };
    let ids = [0x0101_0504];
    let read = super::default_device_storage;
    assert_eq!(read(&make(&ids, &[])).unwrap(), None);
    for value in [0, 1, u32::MAX] {
        let mut flag = FLAG;
        flag[4] = value;
        let data = make(&ids, &[flag]);
        assert_eq!(read(&data).unwrap(), Some(value != 0));
        assert_eq!(extract_native_libs(&data).unwrap(), None);
    }
    for bytes in [
        make(&[ID], &[FLAG]),
        manifest(&ids, &[&[FLAG]]),
        make(&ids, &[FLAG, FLAG]),
    ] {
        assert!(matches!(read(&bytes), Err(ApkError::Axml(_))));
    }
    for (index, value) in [(0, ABSENT), (3, 0x1201_0008), (3, 0x0100_0008)] {
        let mut flag = FLAG;
        flag[index] = value;
        assert!(matches!(read(&make(&ids, &[flag])), Err(ApkError::Axml(_))));
    }
}

#[test]
fn literal_labels_and_references_are_mutually_exclusive() {
    let parse = |attrs: &[[u32; 5]]| {
        super::resources::parse(&named_manifest("label", &[0x0101_0001], &[attrs]))
    };
    let text = [3, 0, 4, 0x0300_0008, 4];
    let reference = [3, 0, ABSENT, 0x0100_0008, 0x7f03_0000];
    let literal = parse(&[text]).unwrap();
    assert_eq!(literal.non_localized_label.as_deref(), Some("other"));
    assert_eq!(literal.resources.label, 0);
    let localized = parse(&[reference]).unwrap();
    assert_eq!(localized.non_localized_label, None);
    assert_eq!(localized.resources.label, reference[4]);
    assert!(parse(&[text, reference]).is_err());
    assert!(parse(&[reference, text]).is_err());
    assert!(parse(&[[3, 0, 1, 0x0300_0008, 4]]).is_err());
    assert!(parse(&[FLAG]).is_err());
}

#[test]
fn backup_content_distinguishes_boolean_xml_and_disallowed_backup() {
    let parse = |attrs: &[[u32; 5]]| {
        super::resources::parse(&named_manifest(
            "fullBackupContent",
            &[0x0101_04eb, 0, 0, 0, 0, 0x0101_0280],
            &[attrs],
        ))
    };
    let disabled = [3, 0, ABSENT, 0x1200_0008, 0];
    let disallowed = [3, 5, ABSENT, 0x1200_0008, 0];
    let reference = [3, 0, ABSENT, 0x0100_0008, 0x7f03_0000];
    assert_eq!(parse(&[disabled]).unwrap().full_backup_content, -1);
    assert_eq!(parse(&[FLAG]).unwrap().full_backup_content, 0);
    assert_eq!(
        parse(&[disabled, disallowed]).unwrap().full_backup_content,
        0
    );
    assert_eq!(
        parse(&[reference]).unwrap().full_backup_content,
        0x7f03_0000
    );
    assert!(parse(&[disabled, reference]).is_err());
    assert!(parse(&[FLAG, disabled]).is_err());
}
