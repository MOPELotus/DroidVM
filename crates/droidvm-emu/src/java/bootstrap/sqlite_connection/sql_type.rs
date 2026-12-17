//! Android 16 DatabaseUtils.java:61–89,1581–1711. SQLiteConnection.java:746,
//! 1113,1300–1303 uses the public type for execution and extended type for caching.
use crate::{java::constructors::throwable, strings, Engine, Error};

pub(super) const STATEMENT_SELECT: i32 = 1;
pub(super) const STATEMENT_UPDATE: i32 = 2;
pub(in crate::java::bootstrap) const STATEMENT_ATTACH: i32 = 3;
const STATEMENT_BEGIN: i32 = 4;
const STATEMENT_COMMIT: i32 = 5;
const STATEMENT_ABORT: i32 = 6;
pub(super) const STATEMENT_PRAGMA: i32 = 7;
pub(in crate::java::bootstrap) const STATEMENT_DDL: i32 = 8;
const STATEMENT_UNPREPARED: i32 = 9;
const STATEMENT_OTHER: i32 = 99;
pub(super) const STATEMENT_WITH: i32 = 100;
const STATEMENT_CREATE: i32 = 101;
const STATEMENT_COMMENT: i32 = 102;

fn prefix(e: &mut Engine, mut units: &[u16]) -> Result<Option<[u8; 3]>, Error> {
    let length = units.len();
    while let [a, b, c, ..] = units {
        match (*a, *b) {
            (0..=32, _) => units = &units[1..],
            (45, 45) => {
                let Some(end) = units.iter().position(|&v| v == 10) else {
                    return Ok(None);
                };
                units = &units[end + 1..];
            }
            (47, 42) => {
                units = &units[2..];
                loop {
                    let Some(star) = units.iter().position(|&v| v == 42) else {
                        return Ok(None);
                    };
                    let Some(&next) = units.get(star + 1) else {
                        // charAt immediately follows indexOf('*') with no bounds check.
                        let message = format!("length={length}; index={length}");
                        return Err(Error::UncaughtJavaException {
                            object: throwable::construct(
                                e,
                                "java/lang/StringIndexOutOfBoundsException",
                                throwable::Message::Text(&message),
                            )?,
                        });
                    };
                    units = &units[star + 2..];
                    if next == 47 {
                        break;
                    }
                }
            }
            _ => {
                // The three-unit switch accepts ASCII only. A multi-letter
                // uppercase mapping cannot fit. Dotless i and long s are
                // the non-ASCII single letters mapping to ASCII in ROOT.
                return Ok(Some([*a, *b, *c].map(|v| match v {
                    0..=127 => (v as u8).to_ascii_uppercase(),
                    0x131 => b'I',
                    0x17f => b'S',
                    _ => 0,
                })));
            }
        }
    }
    Ok(None)
}

pub(super) fn extended(e: &mut Engine, sql: u64) -> Result<i32, Error> {
    // DatabaseUtils.java:1581–1583,1617–1618.
    if sql == 0 {
        let message="Attempt to invoke virtual method 'int java.lang.String.length()' on a null object reference";
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, message)?,
        });
    }
    let units = strings::contents(e, sql)?;
    let Some(key) = prefix(e, &units)? else {
        return Ok(STATEMENT_OTHER);
    };
    Ok(match &key {
        b"SEL" => STATEMENT_SELECT,
        b"INS" | b"UPD" | b"REP" | b"DEL" => STATEMENT_UPDATE,
        b"ATT" => STATEMENT_ATTACH,
        b"COM" | b"END" => STATEMENT_COMMIT,
        b"ROL" => {
            // Search the original statement, including text in comments.
            if units
                .windows(4)
                .any(|s| matches!(s, [32, 84 | 116, 79 | 111, 32]))
            {
                STATEMENT_OTHER
            } else {
                STATEMENT_ABORT
            }
        }
        b"BEG" => STATEMENT_BEGIN,
        b"PRA" => STATEMENT_PRAGMA,
        b"CRE" => STATEMENT_CREATE,
        b"DRO" | b"ALT" => STATEMENT_DDL,
        b"ANA" | b"DET" => STATEMENT_UNPREPARED,
        b"WIT" => STATEMENT_WITH,
        _ => STATEMENT_OTHER,
    })
}

pub(super) fn public(kind: i32) -> i32 {
    match kind {
        STATEMENT_CREATE => STATEMENT_DDL,
        STATEMENT_WITH | STATEMENT_COMMENT => STATEMENT_OTHER,
        _ => kind,
    }
}

impl Engine {
    /// Classify a guest SQL string with the public Android statement type codes.
    pub fn sqlite_statement_type(&mut self, sql: u64) -> Result<i32, Error> {
        extended(self, sql).map(public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_and_public_type_follow_android_even_for_incomplete_sql() {
        let mut e = Engine::new().unwrap();
        for (sql, kind, visible) in [
            ("\0 --x\n/*x*/\tseL", 1, 1),
            ("ſel", 1, 1),
            ("ınsert", 2, 2),
            ("upd", 2, 2),
            ("replace", 2, 2),
            ("delete", 2, 2),
            ("ATT", 3, 3),
            ("begin", 4, 4),
            ("commit", 5, 5),
            ("END", 5, 5),
            ("rollBack", 6, 6),
            ("rollback to foo", 99, 99),
            ("/* To */Rol", 99, 99),
            ("rollback\tto x", 6, 6),
            ("PrAgMa", 7, 7),
            ("create", 101, 8),
            ("DROP", 8, 8),
            ("alter", 8, 8),
            ("analyze", 9, 9),
            ("detach", 9, 9),
            ("with", 100, 99),
            ("/*bad", 99, 99),
            ("--x\rSEL", 99, 99),
            ("selx", 1, 1),
            ("xy", 99, 99),
            ("\u{a0}SEL", 99, 99),
            ("/***/SEL", 99, 99),
        ] {
            let id = e.new_string(sql).unwrap();
            assert_eq!(extended(&mut e, id).unwrap(), kind, "{sql:?}");
            assert_eq!(e.sqlite_statement_type(id).unwrap(), visible, "{sql:?}");
        }
        assert_eq!(public(102), 99);
    }
    #[test]
    fn trailing_star_uses_java_utf16_index() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let sql = e.new_string("/*🚀*").unwrap();
        let Err(Error::UncaughtJavaException { object }) = extended(&mut e, sql) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/StringIndexOutOfBoundsException"
        );
        let message = throwable::message(&mut e, object).unwrap();
        assert!(strings::contents(&e, message)
            .unwrap()
            .iter()
            .copied()
            .eq("length=5; index=5".encode_utf16()));
    }
}
