use super::{unsupported, Error, GuestZone};
use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Timelike};

fn jan(year: i32, month: u32) -> Result<NaiveDate, Error> {
    NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(unsupported)
}
fn start(date: NaiveDate, first: i32, min: i32) -> i32 {
    let back = (date.weekday().number_from_sunday() as i32 - first).rem_euclid(7);
    1 - back + if 7 - back < min { 7 } else { 0 }
}
fn week(y: i32, ordinal: i32, first: i32, min: i32) -> Result<i32, Error> {
    let begin = jan(y, 1)?;
    let next = jan(y + 1, 1)?;
    let mut day = ordinal - start(begin, first, min);
    if day < 0 {
        let prev = jan(y - 1, 1)?;
        day = ordinal + (begin - prev).num_days() as i32 - start(prev, first, min);
    } else if ordinal >= (next - begin).num_days() as i32 + start(next, first, min) {
        return Ok(1);
    }
    Ok(day / 7 + 1)
}
pub(super) fn fields(
    millis: i64,
    zone: GuestZone,
    first: i32,
    min: i32,
) -> Result<[i32; 17], Error> {
    let (base, dst) = zone.offsets(millis.div_euclid(1000))?;
    let local = millis
        .checked_add(i64::from(base + dst) * 1000)
        .ok_or_else(unsupported)?;
    let d = DateTime::from_timestamp_millis(local).ok_or_else(unsupported)?;
    // The cutover year has a discontinuous ordinal and week numbering.
    if d.year() < 1583 {
        return Err(unsupported());
    }
    let day = d.day() as i32;
    let ordinal = d.ordinal() as i32;
    let hour = d.hour() as i32;
    let start_month = start(jan(d.year(), d.month())?, first, min);
    Ok([
        1,
        d.year(),
        d.month0() as i32,
        week(d.year(), ordinal, first, min)?,
        (day - start_month).div_euclid(7) + 1,
        day,
        ordinal,
        d.weekday().number_from_sunday() as i32,
        (day - 1) / 7 + 1,
        hour / 12,
        hour % 12,
        hour,
        d.minute() as i32,
        d.second() as i32,
        d.timestamp_subsec_millis() as i32,
        base * 1000,
        dst * 1000,
    ])
}
pub(in crate::java) fn instant(
    f: &[i32; 17],
    s: &[i32; 17],
    zone: GuestZone,
    lenient: bool,
) -> Result<Option<i64>, Error> {
    let get = |i: usize, default: i32| if s[i] == 0 { default } else { f[i] };
    let year = get(1, 1970);
    let month = get(2, 0);
    let use_ordinal = s[6] > s[5];
    let (first, day) = if use_ordinal {
        (jan(year, 1)?, f[6])
    } else {
        let y = year
            .checked_add(month.div_euclid(12))
            .ok_or_else(unsupported)?;
        (jan(y, month.rem_euclid(12) as u32 + 1)?, get(5, 1))
    };
    let hour = if s[11] >= s[9].max(s[10]) {
        i64::from(f[11])
    } else {
        i64::from(f[10]) + i64::from(f[9]) * 12
    };
    let delta = TimeDelta::try_days(i64::from(day) - 1).ok_or_else(unsupported)?;
    let start = first
        .checked_add_signed(delta)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .ok_or_else(unsupported)?
        .and_utc()
        .timestamp_millis();
    let local = start
        + hour * 3_600_000
        + i64::from(f[12]) * 60_000
        + i64::from(f[13]) * 1000
        + i64::from(f[14]);
    let ms = zone.instant(local.div_euclid(1000))? * 1000 + local.rem_euclid(1000);
    if !lenient {
        let result = fields(ms, zone, 1, 1)?;
        if (0..17).any(|i| s[i] > 1 && result[i] != f[i]) {
            return Ok(None);
        }
    }
    Ok(Some(ms))
}
