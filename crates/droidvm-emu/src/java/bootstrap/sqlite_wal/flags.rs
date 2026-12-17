//! Android 16 SQLiteCompatibilityWalFlags.java:129–143.
//! KeyValueListParser.java:41–43,55–67,77–85,131–137,145–154.
//! TextUtils.java:550–571 and Boolean.java:152–154.
use super::{set, store, write_log, Engine, Error, Operand, LEGACY, OWNER};
use crate::java::{boxed::integer_parse, constructors::throwable};

#[derive(Debug, Default)]
struct Flags<'a> {
    legacy: Option<&'a str>,
    sync: Option<&'a str>,
    truncate: Option<&'a str>,
}

fn parse(input: &str) -> Result<Flags<'_>, &str> {
    let mut flags = Flags::default();
    // SimpleStringSplitter omits the final empty entry. String.trim()
    // removes code units up to U+0020, preserving other Unicode whitespace.
    let trim = |c: char| c <= ' ';
    for pair in input.split_terminator(',') {
        let (key, value) = pair.split_once('=').ok_or(pair)?;
        let value = Some(value.trim_matches(trim));
        match key.trim_matches(trim) {
            "legacy_compatibility_wal_enabled" => flags.legacy = value,
            "wal_syncmode" => flags.sync = value,
            "truncate_size" => flags.truncate = value,
            _ => {}
        }
    }
    Ok(flags)
}

impl Flags<'_> {
    fn legacy(&self) -> bool {
        self.legacy.is_some_and(|s| s.eq_ignore_ascii_case("true"))
    }
    fn truncate(&self) -> i64 {
        let number = self
            .truncate
            .and_then(|text| integer_parse::parse(&text.encode_utf16().collect::<Vec<_>>(), 10));
        i64::from(number.unwrap_or(-1))
    }
}

pub(super) fn apply(e: &mut Engine, input: &str) -> Result<(), Error> {
    let flags = match parse(input) {
        Ok(flags) => flags,
        Err(pair) => {
            let exception = throwable::argument_with_message(
                e,
                &format!("'{pair}' in '{input}' is not a valid key-value pair"),
            )?;
            return write_log(
                e,
                "e",
                &format!("Setting has invalid format: {input}"),
                Some(exception),
            );
        }
    };
    let legacy = flags.legacy();
    set(e, LEGACY, legacy)?;
    // Java evaluates getWALSyncMode() even if the setting contains wal_syncmode.
    let default = e.sqlite_wal_sync_mode()?;
    let mode = match flags.sync {
        Some(text) => e.new_string(text)?,
        None => default,
    };
    store(
        e,
        OWNER,
        "sWALSyncMode",
        "Ljava/lang/String;",
        Operand::Reference(mode),
    )?;
    store(
        e,
        OWNER,
        "sTruncateSize",
        "J",
        Operand::Wide(flags.truncate() as u64),
    )?;
    let text = String::from_utf16(&crate::strings::contents(e, mode)?)
        .map_err(|_| Error::InvalidJavaObject("invalid WAL sync mode UTF-16".into()))?;
    let message=format!("Read compatibility WAL flags: legacy_compatibility_wal_enabled={legacy}, wal_syncmode={text}");
    write_log(e, "i", &message, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn last_key_wins_and_java_digits_trim_and_trailing_separators_are_preserved() {
        let fields = parse(concat!(
            "legacy_compatibility_wal_enabled=yes,",
            "legacy_compatibility_wal_enabled = TrUe ,",
            "wal_syncmode=OFF=0, truncate_size = -１２ ,"
        ))
        .unwrap();
        assert!(fields.legacy());
        assert_eq!(fields.sync, Some("OFF=0"));
        assert_eq!(fields.truncate(), -12);
        assert_eq!(parse("truncate_size=2147483648").unwrap().truncate(), -1);
        assert_eq!(
            parse("truncate_size=+2147483647").unwrap().truncate(),
            i64::from(i32::MAX)
        );
        assert_eq!(
            parse("truncate_size=-2147483648").unwrap().truncate(),
            i64::from(i32::MIN)
        );
        assert_eq!(parse("x=1,,y=2").unwrap_err(), "");
        assert!(!parse("legacy_compatibility_wal_enabled=\u{a0}true")
            .unwrap()
            .legacy());
        assert!(!parse("legacy_compatibility_wal_enabled=1")
            .unwrap()
            .legacy());
    }
}
