use super::component::{ANDROID, IDS};
use crate::axml::pool_tests::pool;

pub(super) const NONE: u32 = u32::MAX;
pub(super) const STR: u32 = 0x0300_0008;
pub(super) const BOOL: u32 = 0x1200_0008;
pub(super) const INT: u32 = 0x1000_0008;
pub(super) type Attr = [u32; 5];
pub(super) const NAME: Attr = [15, 0, NONE, STR, 20];
pub(super) const AUTH: Attr = [15, 5, NONE, STR, 21];
pub(super) const KEY: Attr = [15, 0, NONE, STR, 22];
pub(super) const VALUE: Attr = [15, 7, NONE, STR, 23];

const ORIGINAL_IDS: usize = 15;
const WORDS: &[&str] = &[
    ANDROID,
    "manifest",
    "application",
    "provider",
    "meta-data",
    ".P",
    "a;b",
    "example.Key",
    "example.Value",
    ":worker",
    "c",
    "Other",
    "activity",
    "intent-filter",
    "package",
    "example.app",
    "sharedUserId",
    "Aa",
    ".BB",
    "example.app.P",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "A",
    "Z",
    "uses-sdk",
    "",
    "grant-uri-permission",
    "path-permission",
    "service",
    ":private",
    "remote.process",
    "de.library.Job",
    "example.PERMISSION",
];

pub(super) fn start(xml: &mut Vec<u32>, tag: u32, attrs: &[Attr]) {
    let n = attrs.len() as u32;
    xml.extend([
        0x0010_0102,
        36 + 20 * n,
        1,
        NONE,
        NONE,
        tag,
        0x0014_0014,
        n,
        0,
    ]);
    xml.extend(attrs.iter().flatten());
}
pub(super) fn end(xml: &mut Vec<u32>, tag: u32) {
    xml.extend([0x0010_0103, 24, 1, NONE, NONE, tag]);
}
pub(super) fn manifest(body: impl FnOnce(&mut Vec<u32>)) -> Vec<u8> {
    with_headers(&[[NONE, 29, NONE, STR, 30]], &[], body)
}
pub(super) fn with_headers(
    root: &[Attr],
    app: &[Attr],
    body: impl FnOnce(&mut Vec<u32>),
) -> Vec<u8> {
    with_sdk(root, app, None, body)
}
pub(super) fn with_sdk(
    root: &[Attr],
    app: &[Attr],
    sdk: Option<&[Attr]>,
    body: impl FnOnce(&mut Vec<u32>),
) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut data = Vec::new();
    // Keep the original string indexes stable for the malformed AXML fixtures.
    let (base, extra) = IDS.split_at(ORIGINAL_IDS);
    for s in base
        .iter()
        .map(|&(s, _)| s)
        .chain(WORDS.iter().copied())
        .chain(extra.iter().map(|&(s, _)| s))
    {
        offsets.push(data.len() as u32);
        data.extend([s.len() as u8; 2]);
        data.extend(s.as_bytes());
        data.push(0);
    }
    data.resize(data.len().next_multiple_of(4), 0);
    let mut out = vec![3, 0, 8, 0, 0, 0, 0, 0];
    out.extend(pool(0x100, &offsets, &data, false));
    let mut xml = vec![0x0008_0180, 8 + 4 * (IDS.len() + WORDS.len()) as u32];
    xml.extend(base.iter().map(|&(_, id)| id));
    xml.resize(xml.len() + WORDS.len(), 0);
    xml.extend(extra.iter().map(|&(_, id)| id));
    start(&mut xml, 16, root);
    if let Some(sdk) = sdk {
        start(&mut xml, 44, sdk);
        end(&mut xml, 44);
    }
    start(&mut xml, 17, app);
    body(&mut xml);
    end(&mut xml, 17);
    end(&mut xml, 16);
    out.extend(xml.into_iter().flat_map(u32::to_le_bytes));
    let n = out.len() as u32;
    out[4..8].copy_from_slice(&n.to_le_bytes());
    out
}
pub(super) fn archive(manifest: &[u8]) -> zip::ZipArchive<std::io::Cursor<Vec<u8>>> {
    use std::io::{Cursor, Write};
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "AndroidManifest.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.write_all(manifest).unwrap();
    crate::open_unique(writer.finish().unwrap()).unwrap()
}

pub(super) fn attr(key: &str, ty: u32, value: u32) -> Attr {
    let i = IDS.iter().position(|&(k, _)| k == key).unwrap() as u32;
    [
        15,
        if i < ORIGINAL_IDS as u32 {
            i
        } else {
            i + WORDS.len() as u32
        },
        NONE,
        ty,
        value,
    ]
}

pub(super) fn word(value: &str) -> u32 {
    (ORIGINAL_IDS + WORDS.iter().position(|&word| word == value).unwrap()) as u32
}
