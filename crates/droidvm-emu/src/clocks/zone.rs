//! Guest offsets in seconds east of UTC. All IANA transitions come from
//! chrono-tz's pinned database, never the host zone or its libc.
use crate::{Engine, Error};
use chrono::{DateTime, LocalResult, Offset, TimeZone};
use chrono_tz::{GapInfo, OffsetComponents, Tz};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuestZone {
    Fixed(i32),
    Named(Tz),
}

fn range() -> Error {
    Error::JavaDateEnvironmentUnavailable("timezone conversion out of range".into())
}

impl GuestZone {
    pub(crate) fn offsets(self, seconds: i64) -> Result<(i32, i32), Error> {
        match self {
            Self::Fixed(offset) => Ok((offset, 0)),
            Self::Named(zone) => {
                let date = DateTime::from_timestamp(seconds, 0).ok_or_else(range)?;
                let offset = zone.offset_from_utc_datetime(&date.naive_utc());
                Ok((
                    offset.base_utc_offset().num_seconds() as i32,
                    offset.dst_offset().num_seconds() as i32,
                ))
            }
        }
    }

    pub(crate) fn offset(self, seconds: i64) -> Result<i32, Error> {
        let (base, dst) = self.offsets(seconds)?;
        Ok(base + dst)
    }

    /// Resolve `GregorianCalendar`'s lenient wall time. In an overlap select
    /// the later instant; in a gap move forward by its actual duration.
    pub(crate) fn instant(self, local_seconds: i64) -> Result<i64, Error> {
        let offset = match self {
            Self::Fixed(offset) => offset,
            Self::Named(zone) => {
                let local = DateTime::from_timestamp(local_seconds, 0)
                    .ok_or_else(range)?
                    .naive_utc();
                match zone.from_local_datetime(&local) {
                    LocalResult::Single(t) | LocalResult::Ambiguous(_, t) => {
                        return Ok(t.timestamp())
                    }
                    LocalResult::None => GapInfo::new(&local, &zone)
                        .and_then(|gap| gap.begin)
                        .ok_or_else(range)?
                        .1
                        .fix()
                        .local_minus_utc(),
                }
            }
        };
        local_seconds
            .checked_sub(i64::from(offset))
            .ok_or_else(range)
    }
}

impl Engine {
    /// Configure the guest default timezone from an IANA name. Reject
    /// unrecognized inputs without replacing the previously bound zone.
    pub fn configure_guest_named_timezone(&mut self, name: &str) -> Result<(), Error> {
        let zone = name.parse().map_err(|_| {
            Error::JavaDateEnvironmentUnavailable(format!("unknown guest timezone: {name}"))
        })?;
        self.guest_named_timezone = Some(zone);
        self.guest_fixed_timezone = None;
        Ok(())
    }

    pub(crate) fn guest_timezone(&self) -> Result<GuestZone, Error> {
        match self.guest_named_timezone {
            Some(zone) => Ok(GuestZone::Named(zone)),
            None => self.guest_fixed_timezone().map(GuestZone::Fixed),
        }
    }

    /// Offset in seconds east of UTC at the given Unix timestamp (seconds).
    pub fn guest_timezone_offset(&self, seconds: i64) -> Result<i32, Error> {
        self.guest_timezone()?.offset(seconds)
    }

    /// Interpret a calendar wall time expressed in seconds since local epoch.
    pub fn guest_timezone_instant(&self, local_seconds: i64) -> Result<i64, Error> {
        self.guest_timezone()?.instant(local_seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_zone_snapshots_and_later_configuration_are_independent() {
        let mut e = Engine::new().unwrap();
        assert!(e.guest_timezone_offset(0).is_err());
        e.configure_guest_named_timezone("America/New_York")
            .unwrap();
        let snapshot = e.guest_timezone().unwrap();
        assert!(e.configure_guest_named_timezone("Invalid/City").is_err());
        assert!(e.guest_fixed_timezone().is_err());
        assert_eq!(e.guest_timezone_offset(1_710_053_999).unwrap(), -18_000);
        assert_eq!(e.guest_timezone_offset(1_710_054_000).unwrap(), -14_400);
        e.configure_guest_fixed_timezone(19_800).unwrap();
        assert_eq!(e.guest_timezone_offset(1_710_054_000).unwrap(), 19_800);
        assert_eq!(snapshot.offsets(1_710_054_000).unwrap(), (-18_000, 3600));
        assert!(snapshot.offset(i64::MAX).is_err());
    }

    #[test]
    fn gaps_and_overlaps_follow_lenient_calendar() {
        let ny = GuestZone::Named(chrono_tz::America::New_York);
        // New York 2024-03-10 02:30 -> 07:30Z, 2024-11-03 01:30 -> 06:30Z.
        assert_eq!(ny.instant(1_710_037_800).unwrap(), 1_710_055_800);
        assert_eq!(ny.instant(1_730_597_400).unwrap(), 1_730_615_400);
    }
}
