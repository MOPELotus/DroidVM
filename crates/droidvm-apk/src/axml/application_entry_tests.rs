use super::{application_entry, pool_tests::pool, ApkError, ApplicationEntry};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

type Attribute = [u32; 5];
const ABSENT: u32 = u32::MAX;
const IDS: [u32; 3] = [0x0101_0003, 0x0101_0011, 0x0101_057a];
const STRING: u32 = 0x0300_0008;
const NAME: Attribute = [3, 0, 7, STRING, 7];
const PROCESS: Attribute = [3, 1, ABSENT, STRING, 8];
const FACTORY: Attribute = [3, 2, 9, STRING, 9];

fn start(xml: &mut Vec<u32>, name: u32, attrs: &[Attribute]) {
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

fn manifest(ids: &[u32], apps: &[&[Attribute]]) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut strings = Vec::new();
    for s in [
        "name",
        "process",
        "appComponentFactory",
        "http://schemas.android.com/apk/res/android",
        "manifest",
        "application",
        "activity",
        ".Relative",
        ":worker",
        "Factory",
        "bad\0name",
    ] {
        offsets.push(strings.len() as u32);
        strings.extend([s.len() as u8; 2]);
        strings.extend_from_slice(s.as_bytes());
        strings.push(0);
    }
    strings.resize(strings.len().next_multiple_of(4), 0);
    let mut bytes = vec![3, 0, 8, 0, 0, 0, 0, 0];
    bytes.extend(pool(0x100, &offsets, &strings, false));
    let mut xml = Vec::new();
    if !ids.is_empty() {
        xml.extend([0x0008_0180, 8 + 4 * ids.len() as u32]);
        xml.extend_from_slice(ids);
    }
    start(&mut xml, 4, &[]);
    for attrs in apps {
        start(&mut xml, 5, attrs);
        start(&mut xml, 6, &[NAME, PROCESS]);
        end(&mut xml, 6);
        end(&mut xml, 5);
    }
    end(&mut xml, 4);
    bytes.extend(xml.into_iter().flat_map(u32::to_le_bytes));
    let len = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn from_zip(bytes: &[u8]) -> ApplicationEntry {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("AndroidManifest.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(bytes).unwrap();
    let mut archive = ZipArchive::new(zip.finish().unwrap()).unwrap();
    crate::application_entry(&mut archive).unwrap()
}

#[test]
fn preserves_literal_names_and_ignores_component_attributes() {
    assert_eq!(
        from_zip(&manifest(&IDS, &[&[]])),
        ApplicationEntry::default()
    );
    assert_eq!(
        from_zip(&manifest(&IDS, &[&[PROCESS, FACTORY, NAME]])),
        ApplicationEntry {
            name: Some(".Relative".into()),
            process: Some(":worker".into()),
            app_component_factory: Some("Factory".into()),
        }
    );
}

fn reject(bytes: &[u8]) {
    assert!(matches!(application_entry(bytes), Err(ApkError::Axml(_))));
}

#[test]
fn requires_unique_application_and_consistent_attribute_identity() {
    reject(&manifest(&IDS, &[]));
    reject(&manifest(&IDS, &[&[], &[NAME]]));
    for attr in [NAME, PROCESS, FACTORY] {
        reject(&manifest(&IDS, &[&[attr, attr]]));
        reject(&manifest(&[], &[&[attr]]));
        let mut wrong = IDS;
        wrong[attr[1] as usize] += 1;
        reject(&manifest(&wrong, &[&[attr]]));
        let mut disguised = attr;
        disguised[1] = 6;
        let mut map = [0; 7];
        map[6] = IDS[attr[1] as usize];
        reject(&manifest(&map, &[&[disguised]]));
    }
}

#[test]
fn requires_android_namespace_and_matching_compiled_string() {
    for (index, value) in [
        (0, ABSENT),
        (0, 4),
        (2, 8),
        (2, 99),
        (3, 0x0100_0008), // unresolved resource, even with raw text
        (3, 0x0301_0008), // nonzero reserved byte
        (4, ABSENT),
        (4, 99),
    ] {
        let mut attr = NAME;
        attr[index] = value;
        reject(&manifest(&IDS, &[&[attr]]));
    }
    reject(&manifest(&IDS, &[&[[3, 0, 10, STRING, 10]]]));
}

#[test]
fn default_loader_accepts_omitted_debuggable_but_rejects_ambiguous_metadata() {
    const DEBUG: u32 = 0x0101_000f;
    const FALSE: Attribute = [0, 0, ABSENT, 0x1200_0008, 0];
    let supported = |apps, attributes: &[(&str, u32, Attribute)]| {
        let mut loader = super::Loader {
            apps,
            ..Default::default()
        };
        let pool = ["http://schemas.android.com/apk/res/android".into()];
        for (name, id, attr) in attributes {
            let bytes: Vec<_> = attr.iter().flat_map(|v| v.to_le_bytes()).collect();
            loader.read(name, Some(*id), &bytes, &pool).unwrap();
        }
        loader.supported()
    };
    let valid = ("debuggable", DEBUG, FALSE);
    assert!(supported(1, &[]));
    assert!(supported(1, &[valid]));
    assert!(!supported(0, &[]));
    assert!(!supported(2, &[]));
    assert!(!supported(1, &[valid, valid]));
    for attr in [
        ("debuggable", DEBUG, [0, 0, ABSENT, 0x1200_0008, u32::MAX]),
        ("debuggable", DEBUG, [0, 0, ABSENT, STRING, 0]),
        ("debuggable", DEBUG, [ABSENT, 0, ABSENT, 0x1200_0008, 0]),
        ("debuggable", 0, FALSE),
        ("other", DEBUG, FALSE),
        ("classLoader", 0, FALSE),
        ("other", 0x0101_056b, FALSE),
    ] {
        assert!(!supported(1, &[attr]), "{attr:?}");
    }
}
