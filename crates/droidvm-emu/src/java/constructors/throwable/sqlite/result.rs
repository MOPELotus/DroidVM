//! Android 16 `android_database_SQLiteCommon.cpp`:25–120,136–235.
//! Class selection uses the low byte. The optional symbolic name is for
//! the exact extended code and is limited to Android's pinned name set.
use super::{CLASSES, SQLITE};
use crate::java::constructors::throwable::{construct_native, Message};
use crate::{Engine, Error};

fn leaf(primary: u8) -> &'static str {
    let key = if primary == 26 { 11 } else { primary };
    CLASSES
        .iter()
        .find(|(code, _)| *code == key)
        .and_then(|(_, chain)| chain.last())
        .copied()
        .unwrap_or(SQLITE)
}

// String8 appends C strings up to their first zero byte.
fn c_text(value: &str) -> &str {
    value.split_once('\0').map_or(value, |(head, _)| head)
}

pub(crate) fn sqlite_exception(
    e: &mut Engine,
    extended_code: i32,
    sqlite_message: &str,
    context: Option<&str>,
) -> Result<u64, Error> {
    let primary = extended_code as u8;
    let class = leaf(primary);
    let context = context.map(c_text);
    if primary == 101 {
        return construct_native(
            e,
            class,
            context.map_or(Message::Reference(0), Message::Text),
        );
    }
    let mut message = format!("{} (code {extended_code}", c_text(sqlite_message));
    if let Some(name) = symbol(extended_code) {
        message.push_str(" SQLITE_");
        message.push_str(name);
    }
    message.push(')');
    if let Some(extra) = context {
        message.push_str(": ");
        message.push_str(extra);
    }
    construct_native(e, class, Message::Text(&message))
}

// Result identifiers from sqlite3.h, sorted numerically. Newer SQLite
// identifiers absent from Android's mapping remain decimal-only.
fn symbol(code: i32) -> Option<&'static str> {
    Some(match code {
        0 => "OK",
        1 => "ERROR",
        2 => "INTERNAL",
        3 => "PERM",
        4 => "ABORT",
        5 => "BUSY",
        6 => "LOCKED",
        7 => "NOMEM",
        8 => "READONLY",
        9 => "INTERRUPT",
        10 => "IOERR",
        11 => "CORRUPT",
        12 => "NOTFOUND",
        13 => "FULL",
        14 => "CANTOPEN",
        15 => "PROTOCOL",
        16 => "EMPTY",
        17 => "SCHEMA",
        18 => "TOOBIG",
        19 => "CONSTRAINT",
        20 => "MISMATCH",
        21 => "MISUSE",
        22 => "NOLFS",
        23 => "AUTH",
        24 => "FORMAT",
        25 => "RANGE",
        26 => "NOTADB",
        27 => "NOTICE",
        28 => "WARNING",
        100 => "ROW",
        101 => "DONE",
        256 => "OK_LOAD_PERMANENTLY",
        261 => "BUSY_RECOVERY",
        262 => "LOCKED_SHAREDCACHE",
        264 => "READONLY_RECOVERY",
        266 => "IOERR_READ",
        267 => "CORRUPT_VTAB",
        270 => "CANTOPEN_NOTEMPDIR",
        275 => "CONSTRAINT_CHECK",
        283 => "NOTICE_RECOVER_WAL",
        284 => "WARNING_AUTOINDEX",
        516 => "ABORT_ROLLBACK",
        517 => "BUSY_SNAPSHOT",
        520 => "READONLY_CANTLOCK",
        522 => "IOERR_SHORT_READ",
        526 => "CANTOPEN_ISDIR",
        531 => "CONSTRAINT_COMMITHOOK",
        539 => "NOTICE_RECOVER_ROLLBACK",
        776 => "READONLY_ROLLBACK",
        778 => "IOERR_WRITE",
        782 => "CANTOPEN_FULLPATH",
        787 => "CONSTRAINT_FOREIGNKEY",
        1032 => "READONLY_DBMOVED",
        1034 => "IOERR_FSYNC",
        1038 => "CANTOPEN_CONVPATH",
        1043 => "CONSTRAINT_FUNCTION",
        1290 => "IOERR_DIR_FSYNC",
        1299 => "CONSTRAINT_NOTNULL",
        1546 => "IOERR_TRUNCATE",
        1555 => "CONSTRAINT_PRIMARYKEY",
        1802 => "IOERR_FSTAT",
        1811 => "CONSTRAINT_TRIGGER",
        2058 => "IOERR_UNLOCK",
        2067 => "CONSTRAINT_UNIQUE",
        2314 => "IOERR_RDLOCK",
        2323 => "CONSTRAINT_VTAB",
        2570 => "IOERR_DELETE",
        2579 => "CONSTRAINT_ROWID",
        2826 => "IOERR_BLOCKED",
        3082 => "IOERR_NOMEM",
        3338 => "IOERR_ACCESS",
        3594 => "IOERR_CHECKRESERVEDLOCK",
        3850 => "IOERR_LOCK",
        4106 => "IOERR_CLOSE",
        4362 => "IOERR_DIR_CLOSE",
        4618 => "IOERR_SHMOPEN",
        4874 => "IOERR_SHMSIZE",
        5130 => "IOERR_SHMLOCK",
        5386 => "IOERR_SHMMAP",
        5642 => "IOERR_SEEK",
        5898 => "IOERR_DELETE_NOENT",
        6154 => "IOERR_MMAP",
        6410 => "IOERR_GETTEMPPATH",
        6666 => "IOERR_CONVPATH",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors::throwable, sqlite_exception};

    fn check(
        e: &mut Engine,
        code: i32,
        detail: &str,
        context: Option<&str>,
        class: &str,
        expected: Option<&str>,
    ) {
        let object = sqlite_exception(e, code, detail, context).unwrap();
        assert_eq!(e.java_instances.values[&object].class, class);
        let message = throwable::message(e, object).unwrap();
        match expected {
            None => assert_eq!(message, 0),
            Some(want) => assert_eq!(
                String::from_utf16(&crate::strings::contents(e, message).unwrap()).unwrap(),
                want
            ),
        }
        assert_eq!(crate::jni::pending(e), None);
    }

    #[test]
    fn exact_code_names_and_primary_exception_classes_are_independent() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        check(
            &mut e,
            2067,
            "重复值",
            Some("writing row"),
            "android/database/sqlite/SQLiteConstraintException",
            Some("重复值 (code 2067 SQLITE_CONSTRAINT_UNIQUE): writing row"),
        );
        check(
            &mut e,
            3091,
            "type",
            None,
            "android/database/sqlite/SQLiteConstraintException",
            Some("type (code 3091)"),
        );
        check(
            &mut e,
            26,
            "file",
            Some(""),
            "android/database/sqlite/SQLiteDatabaseCorruptException",
            Some("file (code 26 SQLITE_NOTADB): "),
        );
        check(
            &mut e,
            9,
            "cancel",
            None,
            super::super::CANCELED,
            Some("cancel (code 9 SQLITE_INTERRUPT)"),
        );
        check(
            &mut e,
            522,
            "read\0ignored",
            Some("ctx\0ignored"),
            "android/database/sqlite/SQLiteDiskIOException",
            Some("read (code 522 SQLITE_IOERR_SHORT_READ): ctx"),
        );
        check(&mut e, -1, "", None, SQLITE, Some(" (code -1)"));
        check(
            &mut e,
            0,
            "unknown error",
            Some("context"),
            SQLITE,
            Some("unknown error (code 0 SQLITE_OK): context"),
        );
    }

    #[test]
    fn done_omits_sqlite_details_and_distinguishes_absent_and_empty_context() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let class = "android/database/sqlite/SQLiteDoneException";
        for context in [None, Some(""), Some("no row")] {
            check(&mut e, 101, "irrelevant", context, class, context);
        }
        check(&mut e, 357, "irrelevant", None, class, None);
    }
}
