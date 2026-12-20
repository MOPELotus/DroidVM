//! Delegate calendar normalization, leniency and zone transitions to the same
//! Gregorian implementation as Calendar.getTimeInMillis.
use super::super::calendar::{civil, set_time, zone};
use super::{
    assign, calendar, date, invalid, link, pattern,
    pattern::{tokens, Token},
    slot, strings, symbols, throwable, time, Engine, Error, Returned, Value, OWNER, PARSE_ERROR,
};
use crate::clocks::GuestZone;

struct Input<'a> {
    rest: &'a str,
    symbols: [&'static str; 6],
    year: i32,
    abbreviated: bool,
    zone: GuestZone,
    fields: [i32; 17],
    stamps: [i32; 17],
}

impl Input<'_> {
    fn digits(&mut self, n: usize) -> Option<i32> {
        let n = self
            .rest
            .bytes()
            .take(n)
            .take_while(u8::is_ascii_digit)
            .count();
        let result = self.rest[..n].parse().ok()?;
        self.rest = &self.rest[n..];
        Some(result)
    }
    fn pair(&mut self) -> Option<i32> {
        let pair = self.rest.get(..2)?;
        if !pair.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.rest = &self.rest[2..];
        pair.parse().ok()
    }
    fn offset(&mut self, c: u8, n: usize) -> Option<()> {
        if c == b'X' && self.rest.starts_with('Z') {
            self.rest = &self.rest[1..];
            self.zone = GuestZone::Fixed(0);
            return Some(());
        }
        if c == b'Z' {
            self.rest = self.rest.strip_prefix("GMT").unwrap_or(self.rest);
        }
        let sign = match self.rest.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        self.rest = &self.rest[1..];
        let hour = self.pair()?;
        if (c == b'X' && n == 3) || (c == b'Z' && self.rest.starts_with(':')) {
            self.rest = self.rest.strip_prefix(':')?;
        }
        let minute = if c == b'X' && n == 1 { 0 } else { self.pair()? };
        if hour > 23 || minute > 59 {
            return None;
        }
        self.zone = GuestZone::Fixed(sign * (hour * 3600 + minute * 60));
        Some(())
    }
    fn label(&mut self, rows: &[usize]) -> Option<i32> {
        let (index, name) = rows
            .iter()
            .flat_map(|row| self.symbols[*row].split('|').enumerate())
            .filter(|(_, s)| {
                !s.is_empty()
                    && self
                        .rest
                        .get(..s.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(s))
            })
            .max_by_key(|(_, s)| s.len())?;
        self.rest = &self.rest[name.len()..];
        Some(index as i32)
    }
    fn read(&mut self, list: &[Token]) -> Option<()> {
        for (pos, item) in list.iter().enumerate() {
            let Token::Field(c, n) = *item else {
                if let Token::Literal(literal) = item {
                    self.rest = self.rest.strip_prefix(literal)?;
                }
                continue;
            };
            let width = if matches!(list.get(pos + 1), Some(Token::Field(..))) {
                n
            } else {
                usize::MAX
            };
            let (index, value) = match c {
                b'X' | b'Z' => {
                    self.offset(c, n)?;
                    continue;
                }
                b'y' => {
                    let before = self.rest.len();
                    let mut year = self.digits(width)?;
                    self.abbreviated = n <= 2 && before - self.rest.len() == 2;
                    if self.abbreviated {
                        year = self.year + (year - self.year).rem_euclid(100);
                    }
                    (1, year)
                }
                b'M' | b'L' if n >= 3 => (2, self.label(&[1, 2])?),
                b'M' | b'L' => (2, self.digits(width)? - 1),
                b'd' => (5, self.digits(width)?),
                b'D' => (6, self.digits(width)?),
                b'E' => (7, self.label(&[3, 4])?),
                b'u' => (7, self.digits(width)? % 7 + 1),
                b'a' => (9, self.label(&[5])?),
                b'h' | b'K' => {
                    let h = self.digits(width)?;
                    (10, if c == b'h' && h == 12 { 0 } else { h })
                }
                b'k' | b'H' => {
                    let h = self.digits(width)?;
                    (11, if c == b'k' && h == 24 { 0 } else { h })
                }
                b'm' => (12, self.digits(width)?),
                b's' => (13, self.digits(width)?),
                b'S' => {
                    let before = self.rest.len();
                    let value = self.digits(width.min(3))?;
                    let consumed = before - self.rest.len();
                    let extra = self
                        .rest
                        .bytes()
                        .take(width - consumed)
                        .take_while(u8::is_ascii_digit)
                        .count();
                    self.rest = &self.rest[extra..];
                    (14, value * 10i32.pow((3 - consumed) as u32))
                }
                b'G' if self.label(&[0])? == 1 => continue,
                _ => return None,
            };
            self.fields[index] = value;
            self.stamps[index] = pos as i32 + 2;
        }
        Some(())
    }
}

fn failure(e: &mut Engine, text: &str, rest: &str) -> Result<Returned, Error> {
    let offset = text[..text.len() - rest.len()].encode_utf16().count() as i32;
    let msg = format!("Unparseable date: \"{text}\"");
    let object = throwable::construct(e, PARSE_ERROR, throwable::Message::Text(&msg))?;
    assign(
        e,
        object,
        PARSE_ERROR,
        "errorOffset",
        "I",
        Value::Int(offset),
    )?;
    Err(Error::UncaughtJavaException { object })
}
pub(super) fn parse(e: &mut Engine, id: u64, arg: u64) -> Result<Returned, Error> {
    if arg == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let text =
        String::from_utf16(&strings::contents(e, arg)?).map_err(|_| pattern::unsupported())?;
    let cal = calendar(e, id)?;
    let Value::Int(year) = slot(e, id, OWNER, "defaultCenturyStartYear", "I")? else {
        return Err(invalid());
    };
    let mut input = Input {
        rest: &text,
        symbols: symbols::localized(e, id)?,
        year,
        abbreviated: false,
        zone: zone(e, cal)?,
        fields: [0; 17],
        stamps: [0; 17],
    };
    if input.read(&tokens(e, id)?).is_none() || input.rest.len() == text.len() {
        return failure(e, &text, input.rest);
    }
    let lenient = slot(e, cal, "java/util/Calendar", "lenient", "Z")? == Value::Boolean(true);
    let Some(mut ms) = civil::instant(&input.fields, &input.stamps, input.zone, lenient)? else {
        return failure(e, &text, input.rest);
    };
    if input.abbreviated
        && input.fields[1] == year
        && ms
            < time(
                e,
                link(e, id, OWNER, "defaultCenturyStart", "Ljava/util/Date;")?,
            )?
    {
        input.fields[1] += 100;
        let Some(corrected) = civil::instant(&input.fields, &input.stamps, input.zone, lenient)?
        else {
            return failure(e, &text, input.rest);
        };
        ms = corrected;
    }
    set_time(e, cal, ms)?;
    date(e, None, ms).map(Returned::Reference)
}
