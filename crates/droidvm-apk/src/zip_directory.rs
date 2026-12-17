//! Check central directory records before relying on name-based APK lookups.
use crate::ApkError;
use std::io::{BufReader, Read, Seek, SeekFrom};
use zip::ZipArchive;

const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";
const FIXED_SIZE: usize = 46;

fn invalid() -> ApkError {
    ApkError::InvalidMeta("APK ZIP 中央目录含重名条目或记录数不一致".into())
}

/// Open an APK without allowing the ZIP reader to silently shadow entries.
///
/// The caller supplies a stable, seekable input. Only directory metadata is
/// read twice. No local entries need to be opened or decompressed here.
pub fn open_unique<R: Read + Seek>(mut reader: R) -> Result<ZipArchive<R>, ApkError> {
    // zip 2.6 indexes *decoded* names in an IndexMap, replacing earlier
    // records. Even by_index() only sees the surviving entries. Borrow the
    // reader for the metadata pass so that we can then walk the raw headers
    // without reopening a path or relying on an OS-specific file handle.
    let (start, count) = {
        let archive = ZipArchive::new(BufReader::new(&mut reader))?;
        (archive.central_directory_start(), archive.len())
    };
    check_records(&mut reader, start, count)?;
    reader.rewind()?;
    let archive = ZipArchive::new(reader)?;
    if archive.central_directory_start() != start || archive.len() != count {
        return Err(invalid());
    }
    Ok(archive)
}

fn check_records(
    reader: &mut (impl Read + Seek),
    start: u64,
    count: usize,
) -> Result<(), ApkError> {
    let mut remaining = reader
        .seek(SeekFrom::End(0))?
        .checked_sub(start)
        .ok_or_else(invalid)?;
    reader.seek(SeekFrom::Start(start))?;
    let mut directory = BufReader::new(reader);
    for _ in 0..count {
        remaining = remaining
            .checked_sub(FIXED_SIZE as u64)
            .ok_or_else(invalid)?;
        let mut header = [0; FIXED_SIZE];
        directory.read_exact(&mut header)?;
        if &header[..4] != CENTRAL_HEADER {
            return Err(invalid());
        }
        // APPNOTE 4.3.12: the on-disk name, extra and file comment lengths
        // are unsigned 16-bit byte counts even in ZIP64. Their contents may
        // include header signatures or change length during text decoding.
        let variable: u32 = [28, 30, 32]
            .into_iter()
            .map(|i| u32::from(u16::from_le_bytes([header[i], header[i + 1]])))
            .sum();
        remaining = remaining
            .checked_sub(u64::from(variable))
            .ok_or_else(invalid)?;
        directory.seek_relative(i64::from(variable))?;
    }
    // In a single-disk APK, the next record is EOCD or ZIP64 EOCD. Another
    // central header here means a record disappeared from the name index.
    if remaining < 4 {
        return Err(invalid());
    }
    let mut next = [0; 4];
    directory.read_exact(&mut next)?;
    if !matches!(&next, b"PK\x05\x06" | b"PK\x06\x06") {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::FullFileOptions, CompressionMethod, ZipWriter};

    const COMMENT: &str = "APK PK\x01\x02 comment";

    fn fixture(zip64: bool) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer.set_comment(COMMENT);
        if zip64 {
            writer.set_zip64_comment(Some("PK\x01\x02"));
        }
        let mut options = FullFileOptions::default().compression_method(CompressionMethod::Stored);
        options
            .add_extra_data(0xbeef, CENTRAL_HEADER.to_vec().into_boxed_slice(), true)
            .unwrap();
        for name in ["a.dex", "b.dex"] {
            writer.start_file(name, options.clone()).unwrap();
            writer.write_all(CENTRAL_HEADER).unwrap();
            writer.write_all(name.as_bytes()).unwrap();
        }
        let mut bytes = writer.finish().unwrap().into_inner();
        if zip64 {
            // A ZIP64 comment forces the writer to emit the 64-bit footer.
            // Mark both classic counts as sentinels to exercise ZIP64 lookup
            // without generating 65,535 entries.
            let eocd = bytes.len() - COMMENT.len() - 22;
            bytes[eocd + 8..eocd + 12].fill(0xff);
        }
        bytes
    }

    fn second_header(bytes: &[u8]) -> usize {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let start = archive.by_index_raw(1).unwrap().central_header_start();
        usize::try_from(start).unwrap()
    }

    #[test]
    fn signatures_inside_payload_extra_fields_and_comments_are_not_headers() {
        for zip64 in [false, true] {
            let mut archive = open_unique(Cursor::new(fixture(zip64))).unwrap();
            assert_eq!(archive.len(), 2);
            assert_eq!(archive.comment(), COMMENT.as_bytes());
            assert_eq!(archive.zip64_comment().is_some(), zip64);
            let mut contents = Vec::new();
            archive
                .by_name("b.dex")
                .unwrap()
                .read_to_end(&mut contents)
                .unwrap();
            assert_eq!(contents, b"PK\x01\x02b.dex");
        }
    }

    #[test]
    fn raw_file_comment_length_is_independent_of_text_decoding() {
        let mut bytes = fixture(false);
        let header = second_header(&bytes);
        let eocd = bytes.len() - COMMENT.len() - 22;
        let comment = b"\xffPK\x01\x02";
        bytes[header + 32..header + 34].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        let size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap());
        bytes[eocd + 12..eocd + 16].copy_from_slice(&(size + comment.len() as u32).to_le_bytes());
        bytes.splice(eocd..eocd, comment.iter().copied());
        assert_eq!(open_unique(Cursor::new(bytes)).unwrap().len(), 2);
    }

    #[test]
    fn rejects_a_shadowed_central_name_in_classic_and_zip64_archives() {
        for zip64 in [false, true] {
            let mut bytes = fixture(zip64);
            // ZipWriter disallows duplicates. Change only the second central
            // name. The two local headers and both payloads remain distinct.
            let name = second_header(&bytes) + FIXED_SIZE;
            bytes[name..name + 5].copy_from_slice(b"a.dex");
            assert_eq!(ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), 1);
            assert!(matches!(
                open_unique(Cursor::new(bytes)),
                Err(ApkError::InvalidMeta(_))
            ));
        }
    }

    #[test]
    fn different_raw_names_can_shadow_each_other_after_decoding() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = FullFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("a.dex", options.clone()).unwrap();
        writer.start_file("é.dex", options).unwrap();
        let mut bytes = writer.finish().unwrap().into_inner();
        let archive = open_unique(Cursor::new(&bytes)).unwrap();
        let first = usize::try_from(archive.central_directory_start()).unwrap();
        let second = second_header(&bytes);
        assert_eq!(bytes[first + 9] & 0x08, 0); // CP437
        assert_ne!(bytes[second + 9] & 0x08, 0); // UTF-8

        // Replace the first ASCII character in both headers. The CP437 byte
        // for è remains distinct, but é collides with the two-byte UTF-8 name.
        for (byte, count) in [(0x8a, 2), (0x82, 1)] {
            bytes[30] = byte;
            bytes[first + FIXED_SIZE] = byte;
            assert_eq!(ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), count);
            if count == 2 {
                assert_eq!(open_unique(Cursor::new(&bytes)).unwrap().len(), 2);
            } else {
                assert!(matches!(
                    open_unique(Cursor::new(&bytes)),
                    Err(ApkError::InvalidMeta(_))
                ));
            }
        }
    }

    #[test]
    fn empty_directory_still_opens_for_required_entry_validation() {
        let bytes = ZipWriter::new(Cursor::new(Vec::new())).finish().unwrap();
        assert!(open_unique(bytes).unwrap().is_empty());
    }
}
