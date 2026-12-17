//! SQLiteDatabaseConfiguration.java:222–228,250–274,309–317 (Android 16).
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

impl Engine {
    pub fn sqlite_resolve_journal_mode(&mut self, id: u64) -> Result<u64, Error> {
        let Value::Int(flags) = field(self, id, "openFlags", "I")? else {
            return Err(invalid());
        };
        if flags & READ_ONLY != 0 {
            return literal(self, "");
        }
        let Value::Reference(journal) = field(self, id, "journalMode", STRING)? else {
            return Err(invalid());
        };
        if is_in_memory(self, id)? {
            let mode = if matches_mode(self, journal, "OFF")? {
                "OFF"
            } else {
                "MEMORY"
            };
            return literal(self, mode);
        }
        truncate(self, id, false)?;
        let legacy = journal == 0
            && field(self, id, "syncMode", STRING)? == Value::Reference(0)
            && flags & LEGACY_WAL != 0;
        if flags & WRITE_AHEAD_LOGGING != 0 || legacy || matches_mode(self, journal, "WAL")? {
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
