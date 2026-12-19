//! Android 16 SQLiteConnection.java:361–375,414–473.
use super::{literal, statement, Connection, Engine, Error};
use crate::java::{assignability, bootstrap::log, classes, constructors::throwable};
use crate::strings;

fn mode(e: &mut Engine, id: u64) -> Result<Option<String>, Error> {
    classes::initialize_engine(e, "android/text/TextUtils", e.current_tid)?;
    if id == 0 {
        return Ok(None);
    }
    let units = strings::contents(e, id)?;
    if units.is_empty() {
        return Ok(None);
    }
    if units.iter().any(|&v| v > 127) {
        return Err(Error::JavaLinkingUnavailable(
            "SQLite mode comparison requires ASCII".into(),
        ));
    }
    Ok(Some(String::from_utf16(&units).expect("ASCII")))
}

fn read(e: &mut Engine, connection: u64, sql: u64) -> Result<String, Error> {
    let id = statement::execute_for_string(e, connection, sql)?;
    if id == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    Ok(mode(e, id)?.unwrap_or_default())
}

fn canonical(value: &str) -> &str {
    match value {
        "0" => "OFF",
        "1" => "NORMAL",
        "2" => "FULL",
        "3" => "EXTRA",
        other => other,
    }
}

impl Connection {
    pub(super) fn sync(&self, e: &mut Engine) -> Result<(), Error> {
        let sync = e.sqlite_resolve_sync_mode(self.config)?;
        let Some(desired) = mode(e, sync)? else {
            return Ok(());
        };
        let query = literal(e, "PRAGMA synchronous")?;
        let actual = read(e, self.id, query)?;
        if !canonical(&actual).eq_ignore_ascii_case(canonical(&desired)) {
            let sql = e.new_string(&format!("PRAGMA synchronous={desired}"))?;
            statement::execute(e, self.id, sql)?;
        }
        Ok(())
    }

    pub(super) fn journal(&self, e: &mut Engine) -> Result<(), Error> {
        let journal = e.sqlite_resolve_journal_mode(self.config)?;
        let Some(desired) = mode(e, journal)? else {
            return Ok(());
        };
        let query = literal(e, "PRAGMA journal_mode")?;
        let actual = read(e, self.id, query)?;
        if actual.eq_ignore_ascii_case(&desired) {
            return Ok(());
        }
        let sql = e.new_string(&format!("PRAGMA journal_mode={desired}"))?;
        match read(e, self.id, sql) {
            Ok(result) if result.eq_ignore_ascii_case(&desired) => return Ok(()),
            Ok(_) => (),
            Err(Error::UncaughtJavaException { object }) if locked(e, object)? => (),
            Err(err) => return Err(err),
        }
        let label = super::super::text(e, self.config, "label")?;
        let mut units: Vec<_> = "Could not change the database journal mode of '"
            .encode_utf16()
            .collect();
        units.extend_from_slice(&strings::contents(e, label)?);
        let suffix=format!("' from '{actual}' to '{desired}' because the database is locked.  This usually means that there are other open connections to the database which prevents the database from enabling or disabling write-ahead logging mode.  Proceeding without changing the journal mode.");
        units.extend(suffix.encode_utf16());
        let msg = e.new_utf16_string(&units)?;
        warn(e, msg, None)
    }
}

fn locked(e: &mut Engine, object: u64) -> Result<bool, Error> {
    const OWNER: &str = "android/database/sqlite/SQLiteDatabaseLockedException";
    if !e.java_methods.classes.contains_key(OWNER) {
        return Ok(false);
    }
    assignability::reference(e, object, &format!("L{OWNER};"))
}

pub(super) fn warn(e: &mut Engine, message: u64, cause: Option<u64>) -> Result<(), Error> {
    classes::initialize_engine(e, "android/util/Log", e.current_tid)?;
    let tag = literal(e, "SQLiteConnection")?;
    log::invoke(e, "w", tag, message, cause).map(|_| ())
}

#[test]
fn synchronous_numbers_are_normalized_only_for_comparison() {
    for (number, expected) in [
        ("0", "OFF"),
        ("1", "NORMAL"),
        ("2", "FULL"),
        ("3", "EXTRA"),
        ("4", "4"),
        ("01", "01"),
    ] {
        assert_eq!(canonical(number), expected);
    }
}

#[test]
fn only_busy_errors_are_recoverable_when_switching_journal_mode() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    for (code, recoverable) in [
        (5, true),
        (517, true),
        (6, false),
        (262, false),
        (10, false),
    ] {
        let error = throwable::sqlite_exception(&mut e, code, "failed", None).unwrap();
        assert_eq!(locked(&mut e, error).unwrap(), recoverable, "code {code}");
    }
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn dirty_pager_keeps_the_actual_journal_mode_and_warns_in_the_guest() {
    let (mut e, id, ptr) = super::tests::opened("/db/journal.db", 0x1000_0000);
    let db = Connection::read(&e, id).unwrap();
    let query = literal(&mut e, "PRAGMA journal_mode").unwrap();
    let original = read(&mut e, id, query).unwrap();
    assert_eq!(original, "delete");
    // sqlite3PagerOkToChangeJournalMode refuses the requested MEMORY
    // switch while this transaction has uncommitted pages.
    for sql in ["BEGIN", "CREATE TABLE t(x)"] {
        let command = literal(&mut e, sql).unwrap();
        statement::execute(&mut e, id, command).unwrap();
    }
    let before = e.main_log.records().len();
    db.journal(&mut e).unwrap();
    assert_eq!(e.main_log.records().len(), before + 1);
    let warning = e.main_log.records().back().unwrap();
    let prefix = format!("\x05SQLiteConnection\0Could not change the database journal mode of '/db/journal.db' from '{original}' to 'MEMORY'");
    assert!(warning.starts_with(prefix.as_bytes()));
    assert_eq!(read(&mut e, id, query).unwrap(), original);
    let rollback = literal(&mut e, "ROLLBACK").unwrap();
    statement::execute(&mut e, id, rollback).unwrap();
    db.journal(&mut e).unwrap();
    assert_eq!(read(&mut e, id, query).unwrap(), "memory");
    e.close_sqlite_file(ptr).unwrap();
}
