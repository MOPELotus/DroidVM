//! Android 16 DateTimeFormatterBuilder.java:1780–1819,1922–1951,1952–2115.
//! Store immutable builder operations for the supported numeric fields.
//! The presets also have nested and optional formatter sections.
use crate::Error;
use std::fmt::{self, Write};

#[derive(Clone, Copy, Debug)]
pub(super) enum Part {
    Number(&'static str, u8),
    Variable(&'static str),
    ExtendedYear(&'static str),
    Fraction(u8, u8, bool),
    Literal(char),
    Text(&'static str),
    Optional(&'static [Self]),
    Append(&'static [Self]),
    CaseSensitive(bool),
    Strict(bool),
    Offset(&'static str, &'static str),
    ZoneRegion,
    Instant,
    WeekPrefix,
    WeekdaySeparator,
    DayOfMonth,
}
use Part::{Fraction, Literal, Number};
#[derive(Clone, Debug)]
pub(in crate::java) struct Plan(pub(super) Vec<Part>);

pub(super) fn compile(pattern: &str) -> Result<Plan, Error> {
    let unsupported =
        || Error::JavaLinkingUnavailable("unsupported DateTimeFormatter pattern".into());
    let mut parts = Vec::new();
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        if !ch.is_ascii_alphabetic() {
            if matches!(ch, '\'' | '[' | ']' | '{' | '}' | '#') || ch.len_utf16() != 1 {
                return Err(unsupported());
            }
            parts.push(Literal(ch));
            continue;
        }
        let mut width = 1;
        while chars.next_if_eq(&ch).is_some() {
            if width == 9 {
                return Err(unsupported());
            }
            width += 1;
        }
        let field = match ch {
            'S' => {
                parts.push(Fraction(width, width, false));
                continue;
            }
            'M' | 'L' => "MonthOfYear",
            'd' => "DayOfMonth",
            'H' => "HourOfDay",
            'h' => "ClockHourOfAmPm",
            'k' => "ClockHourOfDay",
            'K' => "HourOfAmPm",
            'm' => "MinuteOfHour",
            's' => "SecondOfMinute",
            _ => return Err(unsupported()),
        };
        if width > 2 {
            return Err(unsupported());
        }
        parts.push(if width == 1 {
            Part::Variable(field)
        } else {
            Number(field, width)
        });
    }
    Ok(Plan(parts))
}

// DateTimeFormatter.java:2176–2179 removes the outer parentheses.
// DateTimeFormatterBuilder.java:2476,2593,2665,2703,2982,3362,3467,
// 3609,3933,4539 describe the individual printer/parser operations.
impl fmt::Display for Plan {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        describe(&self.0, out)
    }
}
fn describe(parts: &[Part], out: &mut fmt::Formatter<'_>) -> fmt::Result {
    for &part in parts {
        match part {
            Part::Variable(field) => write!(out, "Value({field})")?,
            Number(field, width) => write!(out, "Value({field},{width})")?,
            Part::ExtendedYear(field) => write!(out, "Value({field},4,10,EXCEEDS_PAD)")?,
            Fraction(min, max, point) => write!(
                out,
                "Fraction(NanoOfSecond,{min},{max}{})",
                if point { ",DecimalPoint" } else { "" }
            )?,
            Literal(ch) => write!(out, "'{ch}'")?,
            Part::Text(field) => write!(out, "Text({field})")?,
            Part::Optional(nested) | Part::Append(nested) => {
                let (open, close) = if matches!(part, Part::Optional(_)) {
                    ('[', ']')
                } else {
                    ('(', ')')
                };
                out.write_char(open)?;
                describe(nested, out)?;
                out.write_char(close)?;
            }
            Part::CaseSensitive(value) => write!(out, "ParseCaseSensitive({value})")?,
            Part::Strict(value) => write!(out, "ParseStrict({value})")?,
            Part::Offset(pattern, zero) => write!(out, "Offset({pattern},'{zero}')")?,
            Part::ZoneRegion => out.write_str("ZoneRegionId()")?,
            Part::Instant => out.write_str("Instant()")?,
            Part::WeekPrefix => out.write_str("'-W'")?,
            Part::WeekdaySeparator => out.write_str("', '")?,
            Part::DayOfMonth => out.write_str("Value(DayOfMonth,1,2,NOT_NEGATIVE)")?,
        }
    }
    Ok(())
}
