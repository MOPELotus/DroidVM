use crate::Error;
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::{
            GetSystemTimeAdjustment, GetSystemTimeAsFileTime, GetSystemTimePreciseAsFileTime,
        },
        Threading::{GetCurrentThread, GetThreadTimes},
        WindowsProgramming::{
            QueryInterruptTimePrecise, QueryUnbiasedInterruptTime,
            QueryUnbiasedInterruptTimePrecise,
        },
    },
};

const PER_SECOND: i64 = 10_000_000;
const UNIX_EPOCH: i64 = 116_444_736_000_000_000;

fn ticks(t: FILETIME) -> i64 {
    (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime)
}

fn split(ticks: i64) -> (i64, i64) {
    (
        ticks.div_euclid(PER_SECOND),
        ticks.rem_euclid(PER_SECOND) * 100,
    )
}

// A Win32 error number is not a bionic errno.
fn failure(api: &str) -> Error {
    Error::Clock(format!("{api}: {}", std::io::Error::last_os_error()))
}

fn thread_time() -> Result<i64, Error> {
    let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the current-thread pseudo handle is valid here and each output is distinct.
    if unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &raw mut created,
            &raw mut exit,
            &raw mut kernel,
            &raw mut user,
        )
    } == 0
    {
        return Err(failure("GetThreadTimes"));
    }
    ticks(kernel)
        .checked_add(ticks(user))
        .ok_or_else(|| Error::Clock("CPU duration overflow".into()))
}

pub(super) fn sample(id: i32, resolution: bool) -> Result<(i64, i64), Error> {
    if !(0..=7).contains(&id) {
        return Err(Error::UnsupportedImport(format!("clockid={id}")));
    }
    if resolution {
        // Report the representation unit for precise clocks and the host's
        // nominal tick for coarse clocks and scheduler CPU accounting.
        if matches!(id, 2 | 3 | 5 | 6) {
            let (mut adjustment, mut increment, mut disabled) = (0, 0, 0);
            // SAFETY: all three output pointers refer to live local variables.
            if unsafe {
                GetSystemTimeAdjustment(&raw mut adjustment, &raw mut increment, &raw mut disabled)
            } == 0
            {
                return Err(failure("GetSystemTimeAdjustment"));
            }
            return Ok(split(i64::from(increment)));
        }
        return Ok(split(1));
    }
    let value = match id {
        0 | 5 => {
            let mut time = FILETIME::default();
            // SAFETY: both calls initialize the provided FILETIME.
            unsafe {
                if id == 0 {
                    GetSystemTimePreciseAsFileTime(&raw mut time);
                } else {
                    GetSystemTimeAsFileTime(&raw mut time);
                }
            }
            ticks(time) - UNIX_EPOCH
        }
        2 | 3 => thread_time()?,
        _ => {
            let mut value = 0;
            // SAFETY: the output points to a writable u64. Only BOOTTIME
            // includes suspend. RAW shares the unbiased clock on Windows.
            unsafe {
                match id {
                    7 => QueryInterruptTimePrecise(&raw mut value),
                    6 => {
                        if QueryUnbiasedInterruptTime(&raw mut value) == 0 {
                            return Err(failure("QueryUnbiasedInterruptTime"));
                        }
                    }
                    _ => QueryUnbiasedInterruptTimePrecise(&raw mut value),
                }
            }
            i64::try_from(value).map_err(|_| Error::Clock("uptime overflow".into()))?
        }
    };
    Ok(split(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_epoch_and_fraction_are_normalized() {
        assert_eq!(split(-1), (-1, 999_999_900));
        assert_eq!(split(PER_SECOND + 1), (1, 100));
        assert_eq!(
            split(
                ticks(FILETIME {
                    dwHighDateTime: 0x019d_b1de,
                    dwLowDateTime: 0xd53e_8000
                }) - UNIX_EPOCH
            ),
            (0, 0)
        );
    }

    #[test]
    fn coarse_and_precise_clocks_have_positive_resolution() {
        for id in 0..=7 {
            let (s, ns) = sample(id, true).unwrap();
            assert!(s >= 0 && (0..1_000_000_000).contains(&ns) && (s, ns) != (0, 0));
        }
        assert!(sample(5, false).unwrap().0 > 0);
        assert!(sample(1, false).unwrap() <= sample(7, false).unwrap());
    }
}
