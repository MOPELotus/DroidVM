//! Gregorian YEAR subtraction for the date formatter's internal century window.
//! No host calendar, timezone or clock is consulted.
use crate::{Engine, Error};

const DAY: i128 = 86_400_000;

fn days(year: i128, month: i128, day: i128) -> i128 {
    let y = year - i128::from(month <= 2);
    let era = y.div_euclid(400);
    let yo = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    era * 146_097 + yo * 365 + yo / 4 - yo / 100 + (153 * m + 2) / 5 + day - 1 - 719_468
}

fn civil(day: i128) -> (i128, i128, i128) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yo = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yo + era * 400;
    let doy = doe - (365 * yo + yo / 4 - yo / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i128::from(m <= 2), m, d)
}

fn subtract(realtime: i64, zone: crate::clocks::GuestZone) -> Result<(i64, i32), Error> {
    let offset = i128::from(zone.offset(realtime.div_euclid(1000))?) * 1000;
    let local = i128::from(realtime) + offset;
    let (year, month, mut day) = civil(local.div_euclid(DAY));
    let year = year - 80;
    let leap = year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0);
    if month == 2 && day == 29 && !leap {
        day = 28;
    }
    let millis = days(year, month, day) * DAY + local.rem_euclid(DAY);
    let unavailable =
        || Error::JavaDateEnvironmentUnavailable("century window out of range".into());
    let seconds =
        zone.instant(i64::try_from(millis.div_euclid(1000)).map_err(|_| unavailable())?)?;
    Ok((
        i64::try_from(i128::from(seconds) * 1000 + millis.rem_euclid(1000))
            .map_err(|_| unavailable())?,
        i32::try_from(year).map_err(|_| unavailable())?,
    ))
}

impl Engine {
    /// Internal Gregorian century-window arithmetic exposed for environment validation.
    /// Returns the instant in milliseconds and the local Gregorian year.
    pub fn java_gregorian_century_start(&self) -> Result<(i64, i32), Error> {
        let zone = self.guest_timezone()?;
        let (realtime, _) = self.guest_clock.ok_or_else(|| {
            Error::JavaDateEnvironmentUnavailable(
                "century window requires Engine::configure_clock realtime".into(),
            )
        })?;
        let millis = i64::try_from(realtime.as_millis()).map_err(|_| {
            Error::JavaDateEnvironmentUnavailable("realtime exceeds jlong milliseconds".into())
        })?;
        subtract(millis, zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ms(y: i128, m: i128, d: i128, hour: i128, minute: i128) -> i64 {
        (days(y, m, d) * DAY + hour * 3_600_000 + minute * 60_000) as i64
    }

    #[test]
    fn century_window_uses_local_year_and_gregorian_leap_rules() {
        for (input, offset, expected, year) in [
            // Expected instants independently checked with GregorianCalendar,
            // explicit Locale.US and SimpleTimeZone, Gregorian cutover disabled.
            (0, 28800, -2_524_521_600_000, 1890),
            (ms(2000, 2, 29, 12, 0), 0, -1_572_782_400_000, 1920),
            (ms(1980, 2, 29, 12, 0), 0, -2_203_934_400_000, 1900),
            (ms(2001, 1, 1, 0, 30), -28800, -1_546_299_000_000, 1920),
            (ms(1999, 12, 31, 23, 30), 28800, -1_577_925_000_000, 1920),
        ] {
            let mut e = Engine::new().unwrap();
            e.configure_clock(Duration::from_millis(input as u64), Duration::ZERO)
                .unwrap();
            e.configure_guest_fixed_timezone(offset).unwrap();
            e.configure_java_format_locale("US").unwrap();
            assert_eq!(e.java_gregorian_century_start().unwrap(), (expected, year));
        }
    }

    #[test]
    fn named_zone_recomputes_the_historical_offset_without_losing_millis() {
        // JDK 21 GregorianCalendar.add(YEAR, -80): New York kept war time
        // in January 1944, an hour ahead of the January 2024 standard offset.
        let mut e = Engine::new().unwrap();
        e.configure_guest_named_timezone("America/New_York")
            .unwrap();
        e.configure_clock(Duration::from_millis(1_704_110_400_123), Duration::ZERO)
            .unwrap();
        assert_eq!(
            e.java_gregorian_century_start().unwrap(),
            (-820_501_199_877, 1944)
        );
    }

    #[test]
    fn environment_is_required() {
        let mut e = Engine::new().unwrap();
        assert!(
            matches!(e.java_gregorian_century_start(), Err(Error::JavaDateEnvironmentUnavailable(s)) if s.contains("timezone"))
        );
        e.configure_guest_fixed_timezone(0).unwrap();
        assert!(
            matches!(e.java_gregorian_century_start(), Err(Error::JavaDateEnvironmentUnavailable(s)) if s.contains("realtime"))
        );
    }

    #[test]
    fn civil_roundtrip_over_four_centuries() {
        for d in -146_097..=146_097 {
            let (y, m, day) = civil(d);
            assert_eq!(days(y, m, day), d);
        }
    }
}
