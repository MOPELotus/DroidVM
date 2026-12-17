//! Android 16 SQLiteGlobal.java:73–81 and StatFs.java:42–54,72–73.
//! `libcore_io_Linux.cpp:501–510,2633–2644` and `sys_statvfs.cpp:20–22,34–38`
//! copy `f_frsize`, independently of the preferred I/O transfer size.
use super::{fields, Engine, Error, MemberReference, Operand, OBJECT, OWNER};
use crate::java::{bytecode::system_properties, monitor};

fn member(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

impl Engine {
    /// Resolve the page size using the guest's /data filesystem statistics.
    pub fn sqlite_default_page_size(&mut self) -> Result<i32, Error> {
        let Operand::Reference(lock) = fields::read(self, OWNER, &member("sLock", OBJECT), 2)?
        else {
            return Err(Error::InvalidJavaField("SQLiteGlobal.sLock".into()));
        };
        monitor::synchronized(self, lock, |e| {
            let slot = member("sDefaultPageSize", "I");
            let Operand::Word(cached) = fields::read(e, OWNER, &slot, 0)? else {
                return Err(Error::InvalidJavaField(slot.name));
            };
            let size = if cached == 0 {
                let fragment = e
                    .filesystem_statistics_for("/data")
                    .ok_or_else(|| Error::MissingFilesystemStatistics("/data".into()))?
                    .fragment_size as u32;
                fields::write(
                    e,
                    OWNER,
                    "getDefaultPageSize",
                    &slot,
                    0,
                    Operand::Word(fragment),
                )?;
                fragment
            } else {
                cached
            };
            Ok(e.properties
                .text("debug.sqlite.pagesize")
                .and_then(system_properties::integer)
                .unwrap_or(size as i32))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FilesystemStatistics;
    fn statistics(fragment_size: u64) -> FilesystemStatistics {
        FilesystemStatistics {
            magic: 0xef53,
            block_size: 65_536,
            blocks: 1_000_000,
            free_blocks: 500_000,
            available_blocks: 400_000,
            files: 64_000,
            free_files: 60_000,
            name_length: 255,
            fragment_size,
            flags: 0,
        }
    }
    #[test]
    fn missing_data_mount_does_not_cache_or_skip_the_probe_even_with_override() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.properties
            .test_property("debug.sqlite.pagesize", "8192")
            .unwrap();
        e.configure_filesystem_statistics("/data/local", statistics(512))
            .unwrap();
        assert!(
            matches!(e.sqlite_default_page_size(),Err(Error::MissingFilesystemStatistics(path)) if path=="/data")
        );
        let Operand::Reference(lock) =
            fields::read(&mut e, OWNER, &member("sLock", OBJECT), 2).unwrap()
        else {
            panic!()
        };
        assert!(monitor::unlocked(&e, lock).unwrap());
        e.configure_filesystem_statistics("/data", statistics(4096))
            .unwrap();
        assert_eq!(e.sqlite_default_page_size().unwrap(), 8192);
        e.configure_filesystem_statistics("/data", statistics(16_384))
            .unwrap();
        e.properties
            .test_property("debug.sqlite.pagesize", "bad")
            .unwrap();
        assert_eq!(e.sqlite_default_page_size().unwrap(), 4096);
        assert!(monitor::unlocked(&e, lock).unwrap());
    }
    #[test]
    fn zero_retries_the_probe_and_java_narrowing_keeps_the_low_word() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        for (fragment, expected) in [
            (1_u64 << 32, 0),
            (0x1_8000_0000, i32::MIN),
            (2048, i32::MIN),
        ] {
            e.configure_filesystem_statistics("/data", statistics(fragment))
                .unwrap();
            assert_eq!(e.sqlite_default_page_size().unwrap(), expected);
        }
    }
}
