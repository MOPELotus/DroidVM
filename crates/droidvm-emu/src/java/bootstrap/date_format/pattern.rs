use super::{
    arrays, calendar, invalid, link, symbols, throwable, time, Engine, Error, Returned, OWNER,
};
use chrono::{Datelike, Timelike};
use std::fmt::Write;

pub(super) enum Token {
    Literal(String),
    Field(u8, usize),
}
pub(super) fn unsupported() -> Error {
    Error::JavaDateEnvironmentUnavailable("unsupported date field, width or Gregorian range".into())
}

// Use Android's existing compiled pattern, including escaped quotes and long literals.
pub(super) fn tokens(e: &Engine, id: u64) -> Result<Vec<Token>, Error> {
    let array = link(e, id, OWNER, "compiledPattern", "[C")?;
    let mut input = arrays::primitive_bytes(e, array)?
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    let mut out = vec![];
    while let Some(code) = input.next() {
        let tag = usize::from(code >> 8);
        let mut n = usize::from(code & 255);
        if n == 255 {
            n = (usize::from(input.next().ok_or_else(invalid)?) << 16)
                | usize::from(input.next().ok_or_else(invalid)?);
        }
        out.push(match tag {
            100 => Token::Literal(char::from(n as u8).to_string()),
            101 if n <= input.len() => Token::Literal(
                String::from_utf16(&input.by_ref().take(n).collect::<Vec<_>>())
                    .map_err(|_| unsupported())?,
            ),
            _ if (1..=255).contains(&n) => {
                let c = *b"GyMdkHmsSEDFwWahKzZYuXLcbB".get(tag).ok_or_else(invalid)?;
                if !b"GyMdkHmsSEDahKZuXL".contains(&c) {
                    return Err(unsupported());
                }
                Token::Field(c, n)
            }
            _ => return Err(unsupported()),
        });
    }
    Ok(out)
}
fn offset_string(offset: i32, c: u8, n: usize) -> String {
    if c == b'X' && offset == 0 {
        return "Z".into();
    }
    let seconds = offset.unsigned_abs();
    let mut text = format!(
        "{}{:02}",
        if offset < 0 { '-' } else { '+' },
        seconds / 3600
    );
    if c == b'Z' && n == 4 {
        text.insert_str(0, "GMT");
    }
    if c == b'Z' || n > 1 {
        if (c == b'X' && n == 3) || (c == b'Z' && n >= 4) {
            text.push(':');
        }
        write!(text, "{:02}", seconds / 60 % 60).unwrap();
    }
    text
}
fn number(t: chrono::NaiveDateTime, c: u8, n: usize) -> Result<u32, Error> {
    Ok(match c {
        b'y' if n == 2 => t.year() as u32 % 100,
        b'y' => t.year() as u32,
        b'M' | b'L' => t.month(),
        b'd' => t.day(),
        b'D' => t.ordinal(),
        b'u' => t.weekday().number_from_monday(),
        b'k' if t.hour() == 0 => 24,
        b'H' | b'k' => t.hour(),
        b'h' => t.hour12().1,
        b'K' => t.hour() % 12,
        b'm' => t.minute(),
        b's' => t.second(),

        _ => return Err(unsupported()),
    })
}
pub(super) fn format(e: &mut Engine, id: u64, arg: u64) -> Result<Returned, Error> {
    if arg == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let millis = time(e, arg)?;
    let cal = calendar(e, id)?;
    let off = super::super::calendar::zone(e, cal)?.offset(millis.div_euclid(1000))?;
    let local = millis
        .checked_add(i64::from(off) * 1000)
        .ok_or_else(unsupported)?;
    let t = chrono::DateTime::from_timestamp_millis(local)
        .ok_or_else(unsupported)?
        .naive_utc();
    if t.year() < 1583 {
        return Err(unsupported());
    }
    let symbols = symbols::localized(e, id)?;
    let mut text = String::new();
    for token in tokens(e, id)? {
        let Token::Field(c, n) = token else {
            if let Token::Literal(s) = token {
                text.push_str(&s);
            }
            continue;
        };
        let label = match c {
            b'G' => Some((0, 1)),
            b'M' | b'L' if n >= 3 => Some((if n == 3 { 2 } else { 1 }, t.month0())),
            b'E' => Some((if n >= 4 { 3 } else { 4 }, t.weekday().number_from_sunday())),
            b'a' => Some((5, u32::from(t.hour() >= 12))),
            _ => None,
        };
        if let Some((row, index)) = label {
            text.push_str(
                symbols[row]
                    .split('|')
                    .nth(index as usize)
                    .ok_or_else(invalid)?,
            );
        } else if c == b'S' {
            // Android 16 SimpleDateFormat.java:1566: S counts fractional digits.
            let fraction = format!("{:03}", t.nanosecond() / 1_000_000);
            text.push_str(&fraction[..n.min(3)]);
            text.extend(std::iter::repeat_n('0', n.saturating_sub(3)));
        } else if matches!(c, b'Z' | b'X') {
            text.push_str(&offset_string(off, c, n));
        } else {
            write!(text, "{:0n$}", number(t, c, n)?).unwrap();
        }
    }
    super::super::calendar::set_time(e, cal, millis)?;
    e.new_string(&text).map(Returned::Reference)
}
