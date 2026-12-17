//! SQLiteDatabaseConfiguration.java:222–228,250–317 (Android 16).
use super::{assign, field, invalid, is_in_memory, strings, Engine, Error, Value, OWNER, STRING};

const READ_ONLY: i32 = 1;
const WRITE_AHEAD_LOGGING: i32 = 0x2000_0000;
const LEGACY_WAL: i32 = i32::MIN;

fn literal(e: &mut Engine, text: &str) -> Result<u64, Error> {
    e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())
}

// The only tokens tested by these branches are WAL and OFF.
pub(in crate::java::bootstrap) fn matches_mode(
    e: &Engine,
    id: u64,
    upper: &str,
) -> Result<bool, Error> {
    Ok(id != 0
        && strings::contents(e, id)?
            .iter()
            .map(|&c| if (97..=122).contains(&c) { c - 32 } else { c })
            .eq(upper.encode_utf16()))
}

fn truncate(e: &mut Engine, id: u64, value: bool) -> Result<(), Error> {
    assign(
        e,
        id,
        OWNER,
        "shouldTruncateWalFile",
        "Z",
        Value::Boolean(value),
    )
}

enum Wal {
    Disabled,
    Explicit,
    Legacy,
}

fn wal(e: &Engine, flags: i32, journal: u64, sync: u64) -> Result<Wal, Error> {
    // Legacy mode has priority when both flags are present. An explicit
    // empty sync string also prevents legacy compatibility.
    if journal == 0 && sync == 0 && flags & LEGACY_WAL != 0 {
        Ok(Wal::Legacy)
    } else if flags & WRITE_AHEAD_LOGGING != 0 || matches_mode(e, journal, "WAL")? {
        Ok(Wal::Explicit)
    } else {
        Ok(Wal::Disabled)
    }
}

fn mode(e: &Engine, id: u64, name: &str) -> Result<u64, Error> {
    match field(e, id, name, STRING)? {
        Value::Reference(value) => Ok(value),
        _ => Err(invalid()),
    }
}

impl Engine {
    pub fn sqlite_resolve_sync_mode(&mut self, id: u64) -> Result<u64, Error> {
        let Value::Int(flags) = field(self, id, "openFlags", "I")? else {
            return Err(invalid());
        };
        if flags & READ_ONLY != 0 || is_in_memory(self, id)? {
            return literal(self, "");
        }
        let sync = mode(self, id, "syncMode")?;
        crate::java::classes::initialize_engine(self, "android/text/TextUtils", self.current_tid)?;
        if sync != 0 && !strings::contents(self, sync)?.is_empty() {
            return Ok(sync);
        }
        match wal(self, flags, mode(self, id, "journalMode")?, sync)? {
            Wal::Legacy => self.sqlite_compatibility_wal_sync_mode(),
            Wal::Explicit => self.sqlite_wal_sync_mode(),
            Wal::Disabled => self.sqlite_default_sync_mode(),
        }
    }

    pub fn sqlite_resolve_journal_mode(&mut self, id: u64) -> Result<u64, Error> {
        let Value::Int(flags) = field(self, id, "openFlags", "I")? else {
            return Err(invalid());
        };
        if flags & READ_ONLY != 0 {
            return literal(self, "");
        }
        let journal = mode(self, id, "journalMode")?;
        if is_in_memory(self, id)? {
            let mode = if matches_mode(self, journal, "OFF")? {
                "OFF"
            } else {
                "MEMORY"
            };
            return literal(self, mode);
        }
        truncate(self, id, false)?;
        let sync = mode(self, id, "syncMode")?;
        if !matches!(wal(self, flags, journal, sync)?, Wal::Disabled) {
            truncate(self, id, true)?;
            literal(self, "WAL")
        } else if journal != 0 {
            Ok(journal)
        } else {
            self.sqlite_default_journal_mode()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::engine;
    use super::*;
    #[test]
    fn sync_prefers_read_only_and_memory_then_nonempty_override() {
        let mut e = engine();
        let off = e.new_string("OFF").unwrap();
        let empty = literal(&mut e, "").unwrap();
        for (name, flags, expected) in [
            (":memory:", LEGACY_WAL, empty),
            ("/db", READ_ONLY, empty),
            ("/db", WRITE_AHEAD_LOGGING, off),
        ] {
            let path = e.new_string(name).unwrap();
            let id = e.new_sqlite_configuration(path, flags).unwrap();
            assign(&mut e, id, OWNER, "syncMode", STRING, Value::Reference(off)).unwrap();
            truncate(&mut e, id, true).unwrap();
            assert_eq!(e.sqlite_resolve_sync_mode(id).unwrap(), expected);
            check(&e, id, true);
        }
    }

    #[test]
    fn sync_distinguishes_legacy_and_explicit_wal_without_changing_truncation() {
        use crate::java::{bootstrap::class_value::store, classes, fields::Operand};
        const COMPAT: &str = "android/database/sqlite/SQLiteCompatibilityWalFlags";
        const GLOBAL: &str = "android/database/sqlite/SQLiteGlobal";
        let mut e = engine();
        for class in [COMPAT, GLOBAL] {
            classes::initialize_engine(&mut e, class, 1).unwrap();
        }
        let normal = e.new_string("NORMAL").unwrap();
        let full = e.new_string("FULL").unwrap();
        let empty = e.new_string("").unwrap();
        let path = e.new_string("/db").unwrap();
        store(
            &mut e,
            GLOBAL,
            "sDefaultSyncMode",
            STRING,
            Operand::Reference(full),
        )
        .unwrap();
        store(&mut e, COMPAT, "sInitialized", "Z", Operand::Word(1)).unwrap();
        store(
            &mut e,
            COMPAT,
            "sLegacyCompatibilityWalEnabled",
            "Z",
            Operand::Word(1),
        )
        .unwrap();
        store(
            &mut e,
            COMPAT,
            "sWALSyncMode",
            STRING,
            Operand::Reference(normal),
        )
        .unwrap();
        for (flags, sync, expected) in [
            (LEGACY_WAL, 0, normal),
            (LEGACY_WAL | WRITE_AHEAD_LOGGING, 0, normal),
            (LEGACY_WAL, empty, full),
            (WRITE_AHEAD_LOGGING, 0, full),
            (0, 0, full),
        ] {
            let id = e.new_sqlite_configuration(path, flags).unwrap();
            assign(
                &mut e,
                id,
                OWNER,
                "syncMode",
                STRING,
                Value::Reference(sync),
            )
            .unwrap();
            assert_eq!(e.sqlite_resolve_sync_mode(id).unwrap(), expected);
            check(&e, id, false);
        }
    }

    fn check(e: &Engine, id: u64, value: bool) {
        assert_eq!(
            field(e, id, "shouldTruncateWalFile", "Z").unwrap(),
            Value::Boolean(value)
        );
    }
    #[test]
    fn read_only_and_memory_paths_preserve_truncation_state() {
        let mut e = engine();
        for (flags, mode, result) in [
            (READ_ONLY | WRITE_AHEAD_LOGGING, "OFF", ""),
            (WRITE_AHEAD_LOGGING, "wal", "MEMORY"),
            (LEGACY_WAL, "oFf", "OFF"),
        ] {
            let path = e.new_string(":MeMoRy:").unwrap();
            let id = e.new_sqlite_configuration(path, flags).unwrap();
            let journal = e.new_string(mode).unwrap();
            assign(
                &mut e,
                id,
                OWNER,
                "journalMode",
                STRING,
                Value::Reference(journal),
            )
            .unwrap();
            truncate(&mut e, id, true).unwrap();
            assert_eq!(
                e.sqlite_resolve_journal_mode(id).unwrap(),
                literal(&mut e, result).unwrap()
            );
            check(&e, id, true);
        }
    }
    #[test]
    fn explicit_or_legacy_wal_and_parameter_overrides() {
        let mut e = engine();
        let path = e.new_string("/db").unwrap();
        let wal = literal(&mut e, "WAL").unwrap();
        let off = e.new_string("OFF").unwrap();
        let lower = e.new_string("wal").unwrap();
        for (flags, mode, sync, expected) in [
            (LEGACY_WAL, 0, 0, wal),
            (LEGACY_WAL, off, 0, off),
            (WRITE_AHEAD_LOGGING, off, off, wal),
            (0, lower, 0, wal),
            (0, off, off, off),
        ] {
            let id = e.new_sqlite_configuration(path, flags).unwrap();
            for (name, value) in [("journalMode", mode), ("syncMode", sync)] {
                assign(&mut e, id, OWNER, name, STRING, Value::Reference(value)).unwrap();
            }
            truncate(&mut e, id, true).unwrap();
            assert_eq!(e.sqlite_resolve_journal_mode(id).unwrap(), expected);
            check(&e, id, expected == wal);
        }
        let id = e.new_sqlite_configuration(path, LEGACY_WAL).unwrap();
        assign(&mut e, id, OWNER, "syncMode", STRING, Value::Reference(off)).unwrap();
        truncate(&mut e, id, true).unwrap();
        assert!(e.sqlite_resolve_journal_mode(id).is_err());
        check(&e, id, false);
    }
}
