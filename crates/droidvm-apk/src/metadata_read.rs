//! Bounded ZIP reads for APK metadata, including the final CRC check.
use crate::ApkError;
use std::io::{self, ErrorKind, Read, Seek};
use zip::ZipArchive;

fn invalid(reason: &'static str) -> ApkError {
    io::Error::new(ErrorKind::InvalidData, reason).into()
}

pub(super) fn read<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, ApkError> {
    let mut entry = archive.by_name(name)?;
    if !entry.is_file() {
        return Err(invalid("APK 元数据条目不是普通文件"));
    }
    if entry.size() > limit {
        return Err(invalid("APK 元数据条目超过读取上限"));
    }
    let size = usize::try_from(entry.size()).map_err(|_| invalid("APK 元数据条目过大"))?;
    let mut bytes = Vec::new();
    while bytes.len() < size {
        // A forged size must not trigger a large allocation up front.
        // Grow only after the previous chunk was delivered, up to size.
        let start = bytes.len();
        let count = (size - start).min(start.max(8192));
        bytes
            .try_reserve_exact(count)
            .map_err(|_| invalid("APK 元数据缓冲区分配失败"))?;
        bytes.resize(start + count, 0);
        if let Err(error) = entry.read_exact(&mut bytes[start..]) {
            if error.kind() == ErrorKind::UnexpectedEof {
                return Err(invalid("APK 元数据条目短于声明长度"));
            }
            return Err(error.into());
        }
    }

    // zip 2.6 checks the CRC when a nonempty read reaches EOF. Probe even
    // for an empty entry; never append an extra byte to the result.
    loop {
        match entry.read(&mut [0]) {
            Ok(0) => return Ok(bytes),
            Ok(_) => return Err(invalid("APK 元数据条目长于声明长度")),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    const NAME: &str = "assets/test.ini";

    fn fixture(data: &[u8], compression: CompressionMethod) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            NAME,
            SimpleFileOptions::default().compression_method(compression),
        )
        .unwrap();
        zip.write_all(data).unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn directory_offset(bytes: &[u8]) -> usize {
        usize::try_from(
            ZipArchive::new(Cursor::new(bytes))
                .unwrap()
                .central_directory_start(),
        )
        .unwrap()
    }

    fn rejected(bytes: Vec<u8>, limit: u64) {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert!(
            matches!(read(&mut archive, NAME, limit), Err(ApkError::Io(e)) if e.kind() == ErrorKind::InvalidData)
        );
    }

    #[test]
    fn returns_exact_bytes_at_the_limit_including_empty_and_multichunk_entries() {
        for compression in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            for size in [0, 1, 8192, 8193, 32_769] {
                let data = vec![0xc7; size];
                let mut archive =
                    ZipArchive::new(Cursor::new(fixture(&data, compression))).unwrap();
                assert_eq!(read(&mut archive, NAME, size as u64).unwrap(), data);
                assert_eq!(read(&mut archive, NAME, u64::MAX).unwrap(), data);
            }
        }
    }

    #[test]
    fn rejects_announced_sizes_above_the_limit_before_decompression() {
        let mut bytes = fixture(b"abc", CompressionMethod::Deflated);
        rejected(bytes.clone(), 2);
        let start = directory_offset(&bytes);
        bytes[start + 24..start + 28].copy_from_slice(&0xffff_fffe_u32.to_le_bytes());
        rejected(bytes, 32);
    }

    #[test]
    fn rejects_both_short_and_long_payloads_even_with_a_valid_checksum() {
        for compression in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            for declared in [0_u32, 2, 4] {
                let mut bytes = fixture(b"abc", compression);
                let start = directory_offset(&bytes);
                bytes[start + 24..start + 28].copy_from_slice(&declared.to_le_bytes());
                rejected(bytes, u64::from(declared));
            }
        }
    }

    #[test]
    fn eof_probe_detects_an_invalid_crc_for_empty_and_nonempty_entries() {
        for compression in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            for data in [b"".as_slice(), b"abc"] {
                let mut bytes = fixture(data, compression);
                let start = directory_offset(&bytes);
                bytes[start + 16] ^= 1;
                rejected(bytes, data.len() as u64);
            }
        }
    }

    #[test]
    fn rejects_directories_and_symlinks() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_directory("assets/", SimpleFileOptions::default())
            .unwrap();
        zip.add_symlink(NAME, "elsewhere", SimpleFileOptions::default())
            .unwrap();
        let mut archive = ZipArchive::new(zip.finish().unwrap()).unwrap();
        for name in ["assets/", NAME] {
            assert!(
                matches!(read(&mut archive, name, 64), Err(ApkError::Io(e)) if e.kind() == ErrorKind::InvalidData)
            );
        }
    }
}
