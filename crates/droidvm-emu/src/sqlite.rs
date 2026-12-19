//! Explicit guest SQLite library. All pointers, including sqlite3*, live
//! inside the current VM. Never hand guest code a native host pointer.
use crate::{elf, heap, reg_x, Engine, Error};
mod statement;
pub(crate) use statement::{Column, Statement};

#[derive(Clone, Copy)]
pub(super) struct Library {
    open: u64,
    close: u64,
    abort_open: u64,
    statement: u64,
    localized: u64,
}

impl Engine {
    /// Install the separately hash-bound ARM64 SQLite library before first use.
    pub fn install_sqlite_library(&mut self, bytes: &[u8], sha256: &[u8; 32]) -> Result<(), Error> {
        if self.sqlite.is_some() {
            return Err(Error::Elf("SQLite library already installed".into()));
        }
        let input = elf::Input::sqlite(bytes, sha256)?;
        let module = self.start_once(input)?;
        let entry = |name| {
            self.find_symbol(name)
                .filter(|&pc| {
                    self.startup
                        .get(&module.base)
                        .is_some_and(|image| image.executable(pc))
                })
                .ok_or_else(|| Error::Elf(format!("missing SQLite export {name}")))
        };
        self.sqlite = Some(Library {
            open: entry("droidvm_sqlite_open_v1")?,
            close: entry("droidvm_sqlite_close_v1")?,
            abort_open: entry("droidvm_sqlite_abort_open_v1")?,
            statement: entry("droidvm_sqlite_statement_v1")?,
            localized: entry("droidvm_sqlite_register_localized_collators_v1")?,
        });
        Ok(())
    }

    fn sqlite_call(&mut self, entry: u64, args: &[u64]) -> Result<i32, Error> {
        const BUDGET: usize = 20_000_000;
        let mut result = 0;
        self.with_execution(BUDGET, |e, hooks| {
            for (index, value) in args.iter().enumerate() {
                e.uc.reg_write(reg_x(index as u32), *value)?;
            }
            e.execute_entry(hooks, entry, BUDGET)?;
            e.check_guest_return(BUDGET)?;
            result = e.reg(0)? as i32;
            Ok(())
        })?;
        Ok(result)
    }

    // Android 16 android_database_SQLiteConnection.cpp:115–190. The Java
    // caller validates the locale before enabling Android SQL functions.
    pub(crate) fn open_sqlite_file(
        &mut self,
        name: &[u8],
        flags: i32,
        size: i32,
        count: i32,
    ) -> Result<Result<u64, i32>, Error> {
        let api = self
            .sqlite
            .ok_or_else(|| Error::JavaLinkingUnavailable("SQLiteConnection.nativeOpen".into()))?;
        self.require_idle_execution()?;
        if name.contains(&0) || name.len() > 4095 {
            return Err(Error::InvalidJavaObject("invalid SQLite path".into()));
        }
        let slot = heap::allocate(self, 9 + name.len() as u64)?
            .ok_or_else(|| Error::Elf("SQLite argument allocation failed".into()))?;
        let result = (|| {
            self.write(slot, &[0; 8])?;
            self.write(slot + 8, name)?;
            self.write(slot + 8 + name.len() as u64, &[0])?;
            let rc = self.sqlite_call(
                api.open,
                &[
                    slot + 8,
                    u64::from(flags as u32),
                    u64::from(size as u32),
                    u64::from(count as u32),
                    slot,
                ],
            )?;
            match (rc, self.read_u64(slot)?) {
                (0, 0) => Err(Error::Elf("SQLite open returned no handle".into())),
                (0, ptr) => Ok(Ok(ptr)),
                (error, 0) => Ok(Err(error)),
                _ => Err(Error::Elf("SQLite failed open retained a handle".into())),
            }
        })();
        heap::release(self, slot)?;
        result
    }

    // Android 16 android_database_SQLiteConnection.cpp:383–394. ASCII is
    // byte-identical under GetStringUTFChars and the guest C interface.
    pub(crate) fn register_sqlite_localized_collators(
        &mut self,
        ptr: u64,
        locale: &str,
    ) -> Result<i32, Error> {
        if !matches!(locale, "en_US" | "en-US") {
            return Err(Error::JavaLinkingUnavailable(format!(
                "SQLite localized collators for {locale:?}"
            )));
        }
        let api = self
            .sqlite
            .ok_or_else(|| Error::Elf("missing guest SQLite library".into()))?;
        self.require_idle_execution()?;
        let slot = heap::allocate(self, locale.len() as u64 + 1)?
            .ok_or_else(|| Error::Elf("SQLite locale allocation failed".into()))?;
        let result = (|| {
            self.write(slot, locale.as_bytes())?;
            self.write(slot + locale.len() as u64, &[0])?;
            self.sqlite_call(api.localized, &[ptr, slot])
        })();
        heap::release(self, slot)?;
        result
    }

    // Used exclusively for an unpublished connection abandoned by the VM.
    pub(crate) fn abort_sqlite_open(&mut self, ptr: u64) -> Result<(), Error> {
        let api = self
            .sqlite
            .ok_or_else(|| Error::Elf("missing guest SQLite library".into()))?;
        let rc = self.sqlite_call(api.abort_open, &[ptr])?;
        if rc != 0 {
            return Err(Error::Elf(format!("SQLite abort open returned {rc}")));
        }
        Ok(())
    }

    pub(crate) fn close_sqlite_file(&mut self, ptr: u64) -> Result<(), Error> {
        let api = self
            .sqlite
            .ok_or_else(|| Error::Elf("missing guest SQLite library".into()))?;
        let rc = self.sqlite_call(api.close, &[ptr])?;
        if rc != 0 {
            return Err(Error::Elf(format!("SQLite close returned {rc}")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn localized_collations_use_primary_strength_on_one_connection() {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/sqlite/libdroidvm_sqlite.so"),
        )
        .unwrap();
        let mut e = Engine::new().unwrap();
        e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
            .unwrap();
        let open = |e: &mut Engine| {
            e.open_sqlite_file(b":memory:", 0x1000_0000, -1, -1)
                .unwrap()
                .unwrap()
        };
        let db = open(&mut e);
        let other = open(&mut e);
        let query: Vec<_> = concat!(
            "SELECT 'W' = 'w' COLLATE LOCALIZED",
            " AND 'Az' = 'aZ' COLLATE PHONEBOOK",
            " AND 'Z' > 'aa' COLLATE LOCALIZED",
            " AND '_' < '-' COLLATE PHONEBOOK",
            " AND 'A' < 'aa' COLLATE LOCALIZED",
        )
        .encode_utf16()
        .collect();
        for name in ["en", "de_DE", "", "en_US\0x", "en_US_POSIX"] {
            assert!(matches!(
                e.register_sqlite_localized_collators(db, name),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        assert!(e.sqlite_prepare(db, &query).is_err());
        for name in ["en_US", "en-US"] {
            assert_eq!(e.register_sqlite_localized_collators(db, name).unwrap(), 0);
            let stmt = e.sqlite_prepare(db, &query).unwrap();
            assert_eq!(e.sqlite_long(db, stmt.ptr).unwrap(), 1);
            e.sqlite_finalize(db, stmt.ptr).unwrap();
            assert!(e.sqlite_prepare(other, &query).is_err());
        }
        e.close_sqlite_file(other).unwrap();
        e.close_sqlite_file(db).unwrap();
    }

    #[test]
    #[ignore = "run tests/sqlite/build.sh first"]
    fn opens_validated_sqlite_in_guest_and_releases_failed_opens() {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/sqlite/libdroidvm_sqlite.so"),
        )
        .unwrap();
        let hash = Sha256::digest(&bytes).into();
        let mut e = Engine::new().unwrap();
        let path = b"/db/example.db";
        e.mount_writable(b"/db").unwrap();
        assert!(e.install_sqlite_library(&bytes, &[0; 32]).is_err());
        assert!(e.sqlite.is_none());
        e.install_sqlite_library(&bytes, &hash).unwrap();
        assert!(e.install_sqlite_library(&bytes, &hash).is_err());
        assert_eq!(e.open_sqlite_file(path, 1, -1, -1).unwrap(), Err(14));
        assert!(e.writable_file_bytes("/db/example.db").is_none());
        let ptr = e
            .open_sqlite_file(path, 0x1000_0021, 0, 0)
            .unwrap()
            .unwrap();
        assert_eq!(e.writable_file_bytes("/db/example.db"), Some(vec![]));
        e.close_sqlite_file(ptr).unwrap();
        let second = e.open_sqlite_file(path, 1, -1, -1).unwrap().unwrap();
        e.close_sqlite_file(second).unwrap();
        let third = e
            .open_sqlite_file(b":memory:", 0x1000_0000, 128, 8)
            .unwrap()
            .unwrap();
        e.close_sqlite_file(third).unwrap();
    }
}
