//! Android LP64 timespec and per-guest-thread errno; explicit libc time and host CPU accounting.
mod zone;
use crate::{syscall::Abi, Engine, Error};
use std::{collections::HashMap, time::Duration};
pub(crate) use zone::GuestZone;

/// Host thread CPU consumed during native guest invocations (including JNI dispatch).
/// Idle time and work outside an invocation are excluded. This measures emulator
/// CPU consumption, not an estimate of physical ARM instruction timing.
#[derive(Debug, Default)]
pub(crate) struct CpuClock {
    totals: HashMap<u32, Duration>,
    active: Option<(u32, Duration)>,
}

impl CpuClock {
    pub fn begin(&mut self, tid: u32) -> Result<(), Error> {
        if self.active.is_some() {
            return Err(Error::Clock("nested CPU accounting interval".into()));
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.active = Some((tid, cpu_now()?));
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = tid;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        if let Some((tid, start)) = self.active.take() {
            let delta = cpu_now()?
                .checked_sub(start)
                .ok_or_else(|| Error::Clock("host CPU clock regressed".into()))?;
            let total = self.totals.entry(tid).or_default();
            *total = total
                .checked_add(delta)
                .ok_or_else(|| Error::Clock("CPU duration overflow".into()))?;
        }
        Ok(())
    }

    fn read(&self, tid: Option<u32>) -> Result<Duration, Error> {
        let mut total = Duration::ZERO;
        for (thread, value) in &self.totals {
            if tid.is_none() || tid == Some(*thread) {
                total = total
                    .checked_add(*value)
                    .ok_or_else(|| Error::Clock("CPU duration overflow".into()))?;
            }
        }
        if let Some((thread, start)) = self.active {
            if tid.is_none() || tid == Some(thread) {
                let delta = cpu_now()?
                    .checked_sub(start)
                    .ok_or_else(|| Error::Clock("host CPU clock regressed".into()))?;
                total = total
                    .checked_add(delta)
                    .ok_or_else(|| Error::Clock("CPU duration overflow".into()))?;
            }
        }
        Ok(total)
    }
}

fn cpu_now() -> Result<Duration, Error> {
    let (seconds, nanos) = sample(3, false)?;
    Ok(Duration::new(seconds as u64, nanos as u32))
}

impl Engine {
    /// Configure a guest timezone with a constant UTC offset, in seconds east
    /// of UTC. This input is independent of the frozen clock. Named zones and
    /// their historical/DST rules are not represented by this API.
    pub fn configure_guest_fixed_timezone(&mut self, seconds: i32) -> Result<(), Error> {
        if !(-64_800..=64_800).contains(&seconds) {
            return Err(Error::JavaDateEnvironmentUnavailable(
                "fixed timezone offset must be within +/-18 hours".into(),
            ));
        }
        self.guest_fixed_timezone = Some(seconds);
        self.guest_named_timezone = None;
        Ok(())
    }

    /// Return the explicitly configured guest fixed offset; never use the host.
    pub fn guest_fixed_timezone(&self) -> Result<i32, Error> {
        self.guest_fixed_timezone.ok_or_else(|| {
            Error::JavaDateEnvironmentUnavailable(
                "default timezone requires Engine::configure_guest_fixed_timezone or configure_guest_named_timezone".into(),
            )
        })
    }

    /// Set a frozen libc snapshot (Unix time and elapsed time). Advance explicitly.
    /// Realtime may move backwards, monotonic time may only advance or stay fixed.
    pub fn configure_clock(
        &mut self,
        realtime: Duration,
        monotonic: Duration,
    ) -> Result<(), Error> {
        if realtime.max(monotonic).as_secs() > i64::MAX as u64 {
            return Err(Error::Clock("guest time exceeds time_t".into()));
        }
        if self.guest_clock.is_some_and(|(_, old)| monotonic < old) {
            return Err(Error::Clock("guest monotonic clock regressed".into()));
        }
        if self.process_start_monotonic.is_none() {
            self.process_start_monotonic = Some(monotonic);
        }
        self.guest_clock = Some((realtime, monotonic));
        Ok(())
    }

    /// Set guest kernel hrtimer and coarse tick resolutions. The frozen
    /// clock values describe instants and do not imply either resolution.
    pub fn configure_clock_resolution(
        &mut self,
        precise: Duration,
        coarse: Duration,
    ) -> Result<(), Error> {
        if precise.is_zero() || coarse < precise || coarse.as_secs() != 0 {
            return Err(Error::Clock(
                "expected 0 < precise <= coarse < 1 second".into(),
            ));
        }
        self.clock_resolution_ns = Some((precise.subsec_nanos(), coarse.subsec_nanos()));
        Ok(())
    }

    // Android common 6.12 posix-timers.c:188–192,217–222,1453–1550
    // and posix-cpu-timers.c:160–176,1601–1628. CPUCLOCK_SCHED reports
    // one nanosecond, independently of the accounting tick.
    fn clock_resolution(&self, id: i32) -> Result<i64, Error> {
        if matches!(id, 2 | 3) {
            return Ok(1);
        }
        let (precise, coarse) = self.clock_resolution_ns.ok_or_else(|| {
            Error::Clock("clock_getres requires Engine::configure_clock_resolution".into())
        })?;
        Ok(i64::from(if matches!(id, 5 | 6) {
            coarse
        } else {
            precise
        }))
    }

    pub(crate) fn libc_time(&self, id: i32) -> Result<(i64, i64), Error> {
        let (wall, mono) = self
            .guest_clock
            .ok_or_else(|| Error::Clock("libc requires Engine::configure_clock".into()))?;
        let value = if matches!(id, 0 | 5) { wall } else { mono };
        Ok((value.as_secs() as i64, i64::from(value.subsec_nanos())))
    }
}

pub fn supports(name: &str) -> bool {
    matches!(
        name,
        "gettimeofday" | "clock_gettime" | "clock_getres" | "__errno" | "time" | "nanosleep"
    )
}

const NS_PER_SEC: i64 = 1_000_000_000;
const EINVAL: u32 = 22;

// Android 16 bionic nanosleep.cpp: a relative sleep on CLOCK_MONOTONIC.
// A zero interval returns immediately. The VM parks the thread on its own
// deadline, so a sleep never blocks the whole entry; an expired deadline
// resumes it with the original return value.
fn nanosleep(engine: &mut Engine) -> Result<(), Error> {
    let request = engine.reg(0)?;
    let remain = engine.reg(1)?;
    if request == 0 {
        return failure(engine, EINVAL);
    }
    let seconds = i64::from_le_bytes(engine.read(request, 8)?.try_into().unwrap());
    let nanos = i64::from_le_bytes(engine.read(request + 8, 8)?.try_into().unwrap());
    // The kernel validates tv_nsec before converting the interval.
    if !(0..NS_PER_SEC).contains(&nanos) || seconds < 0 {
        return failure(engine, EINVAL);
    }
    let total = crate::cond_deadline::nanoseconds(seconds, nanos);
    if total == 0 {
        return engine.set_ret(0);
    }
    if remain != 0 {
        // `remain` is only written when a signal interrupts the sleep. The VM
        // does not deliver signals to a sleeping guest thread, so it stays
        // untouched; a zeroed timespec would claim an interruption that never
        // happened.
        crate::libc_memory::access(engine, remain, 16, true)?;
    }
    let key = crate::scheduler::Wait::Sleep(total);
    // A completed sleep resumes by replaying this import. Recognize that replay
    // and report success instead of arming a second deadline.
    if engine.scheduler.take_retry(key) && engine.scheduler.take_timeout(engine.current_tid, key) {
        return engine.set_ret(0);
    }
    let now = crate::cond_deadline::now()?;
    engine.scheduler.arm(engine.current_tid, now + total);
    Err(Error::SleepBlocked(total))
}

pub(crate) fn errno_cell(engine: &Engine) -> Result<u64, Error> {
    crate::tls::errno_address(engine)
}

pub(crate) fn set_errno(engine: &mut Engine, errno: u32) -> Result<(), Error> {
    let address = errno_cell(engine)?;
    crate::libc_memory::write(engine, address, &errno.to_le_bytes())
}

pub(crate) fn failure(engine: &mut Engine, errno: u32) -> Result<(), Error> {
    set_errno(engine, errno)?;
    engine.set_ret(u64::MAX)
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if name == "__errno" {
        let address = errno_cell(engine)?;
        return engine.set_ret(address);
    }
    if name == "nanosleep" {
        return nanosleep(engine);
    }
    if matches!(name, "gettimeofday" | "time") {
        let p = engine.reg(0)?;
        if name == "gettimeofday" && p == 0 {
            return engine.set_ret(0);
        }
        let (seconds, nanos) = engine.libc_time(0)?;
        if name == "gettimeofday" {
            return store_pair(engine, p, seconds, nanos / 1000, Abi::Libc);
        }
        if p == 0 {
            return engine.set_ret(seconds as u64);
        }
        return store(engine, p, &seconds.to_le_bytes(), seconds as u64, Abi::Libc);
    }
    query(engine, name, 0, Abi::Libc)
}

// Android common 6.12 kernel/time/posix-timers.c:1155–1170,1275–1290.
// Only clock_getres permits a null result. A raw SVC returns a negative
// errno in x0, while the syscall wrapper and direct libc import set TLS.
pub(crate) fn query(engine: &mut Engine, name: &str, base: u32, abi: Abi) -> Result<(), Error> {
    let id = engine.reg(base)? as i32;
    let address = engine.reg(base + 1)?;
    if !matches!(id, 0..=7) {
        // Dynamic/alarm/TAI clocks require their own guest resource model.
        // Linux UAPI reserves 10 (CLOCK_SGI_CYCLE) after driver removal.
        if id < 0 || matches!(id, 8 | 9 | 11) {
            return Err(Error::UnsupportedImport(format!("{name}(clockid={id})")));
        }
        return abi.failure(engine, 22);
    }
    if name == "clock_getres" {
        if address == 0 {
            return engine.set_ret(0);
        }
        return store_pair(engine, address, 0, engine.clock_resolution(id)?, abi);
    }
    let (seconds, nanos) = if matches!(id, 2 | 3) {
        if !cfg!(any(windows, target_os = "linux")) {
            return Err(Error::UnsupportedImport(
                "guest CPU clock backend for this host".into(),
            ));
        }
        let time = engine.cpu_clock.read(if id == 3 {
            Some(engine.current_tid)
        } else {
            None
        })?;
        let seconds = i64::try_from(time.as_secs())
            .map_err(|_| Error::Clock("timespec seconds overflow".into()))?;
        (seconds, i64::from(time.subsec_nanos()))
    } else {
        engine.libc_time(id)?
    };
    store_pair(engine, address, seconds, nanos, abi)
}
fn store_pair(
    engine: &mut Engine,
    address: u64,
    seconds: i64,
    fraction: i64,
    abi: Abi,
) -> Result<(), Error> {
    let mut bytes = [0_u8; 16];
    bytes[..8].copy_from_slice(&seconds.to_le_bytes());
    bytes[8..].copy_from_slice(&fraction.to_le_bytes());
    store(engine, address, &bytes, 0, abi)
}
fn store(
    engine: &mut Engine,
    address: u64,
    bytes: &[u8],
    result: u64,
    abi: Abi,
) -> Result<(), Error> {
    // Validate write permissions across the whole range before the host copy. Host
    // Unicorn reads/writes bypass page permissions; a writable page need not be readable.
    if address == 0 || address.checked_add(bytes.len() as u64).is_none() {
        return abi.failure(engine, 14);
    }
    match crate::libc_memory::write(engine, address, bytes) {
        Ok(()) => {}
        Err(Error::Unicorn(
            unicorn_engine::uc_error::WRITE_UNMAPPED | unicorn_engine::uc_error::WRITE_PROT,
        )) => return abi.failure(engine, 14),
        Err(error) => return Err(error),
    }
    // Successful libc calls preserve the guest thread's existing errno.
    engine.set_ret(result)
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::sample;

pub(crate) fn scheduler_time() -> Result<(i64, i64), Error> {
    sample(crate::cond_deadline::MONOTONIC, false)
}

#[cfg(target_os = "linux")]
fn sample(id: i32, resolution: bool) -> Result<(i64, i64), Error> {
    let host_id = match id {
        0 => libc::CLOCK_REALTIME,
        1 => libc::CLOCK_MONOTONIC,
        2 | 3 => libc::CLOCK_THREAD_CPUTIME_ID,
        4 => libc::CLOCK_MONOTONIC_RAW,
        5 => libc::CLOCK_REALTIME_COARSE,
        6 => libc::CLOCK_MONOTONIC_COARSE,
        7 => libc::CLOCK_BOOTTIME,
        _ => return Err(Error::UnsupportedImport(format!("clockid={id}"))),
    };
    let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: libc receives a valid pointer to writable host timespec storage.
    let status = unsafe {
        if resolution {
            libc::clock_getres(host_id, time.as_mut_ptr())
        } else {
            libc::clock_gettime(host_id, time.as_mut_ptr())
        }
    };
    if status != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: a successful clock_gettime/clock_getres initialized the timespec.
    let time = unsafe { time.assume_init() };
    // libc uses narrower integer fields on some 32-bit Linux hosts.
    #[allow(clippy::unnecessary_cast)]
    let result = (time.tv_sec as i64, time.tv_nsec as i64);
    Ok(result)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn sample(_id: i32, _resolution: bool) -> Result<(i64, i64), Error> {
    Err(Error::UnsupportedImport(
        "native clock backend for this host".into(),
    ))
}

#[cfg(test)]
mod nanosleep_tests {
    use super::*;
    use crate::RegisterARM64;

    fn timespec(e: &mut Engine, seconds: i64, nanos: i64) -> u64 {
        let address = e.alloc_data(16, 8).unwrap();
        e.write(address, &seconds.to_le_bytes()).unwrap();
        e.write(address + 8, &nanos.to_le_bytes()).unwrap();
        address
    }

    #[test]
    fn a_zero_interval_returns_immediately_without_arming_a_deadline() {
        let mut e = Engine::new().unwrap();
        let request = timespec(&mut e, 0, 0);
        e.uc.reg_write(RegisterARM64::X0, request).unwrap();
        e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
        call(&mut e, "nanosleep").unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        assert!(!e.scheduler.has_timers());
    }

    #[test]
    fn an_invalid_timespec_sets_einval_and_returns_minus_one() {
        let mut e = Engine::new().unwrap();
        for (seconds, nanos) in [(0, 1_000_000_000), (0, -1), (-1, 0), (1, 1_000_000_000)] {
            let request = timespec(&mut e, seconds, nanos);
            e.uc.reg_write(RegisterARM64::X0, request).unwrap();
            e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
            call(&mut e, "nanosleep").unwrap();
            assert_eq!(e.reg(0).unwrap(), u64::MAX, "{seconds}.{nanos}");
        }
        // A null request is EINVAL too.
        e.uc.reg_write(RegisterARM64::X0, 0).unwrap();
        e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
        call(&mut e, "nanosleep").unwrap();
        assert_eq!(e.reg(0).unwrap(), u64::MAX);
        assert!(!e.scheduler.has_timers());
    }

    #[test]
    fn a_positive_interval_arms_a_deadline_and_reports_the_block() {
        let mut e = Engine::new().unwrap();
        let request = timespec(&mut e, 0, 1_000_000);
        let remain = e.alloc_data(16, 8).unwrap();
        e.write(remain, &[0xff; 16]).unwrap();
        e.uc.reg_write(RegisterARM64::X0, request).unwrap();
        e.uc.reg_write(RegisterARM64::X1, remain).unwrap();
        let result = call(&mut e, "nanosleep");
        assert!(matches!(result, Err(Error::SleepBlocked(nanos)) if nanos == 1_000_000));
        assert!(e.scheduler.has_timers());
        // `remain` is untouched: no signal interrupted this sleep.
        assert_eq!(e.read(remain, 16).unwrap(), [0xff; 16]);
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64, TLS_BASE, TLS_SIZE};
    const WALL: Duration = Duration::new(12345, 987_654_321);
    const MONO: Duration = Duration::from_secs(42);
    fn configured_engine() -> Engine {
        let mut e = Engine::new().unwrap();
        e.configure_clock(WALL, MONO).unwrap();
        e.configure_clock_resolution(Duration::from_nanos(1), Duration::from_millis(4))
            .unwrap();
        e
    }

    fn invoke(engine: &mut Engine, name: &str, id: u64, pointer: u64) -> Result<u64, Error> {
        engine.set_ret(id)?;
        engine.uc.reg_write(RegisterARM64::X1, pointer)?;
        call(engine, name)?;
        engine.reg(0)
    }

    fn time(engine: &Engine, address: u64) -> Duration {
        let bytes = engine.read(address, 16).unwrap();
        let seconds = i64::from_le_bytes(bytes[..8].try_into().unwrap());
        let nanos = i64::from_le_bytes(bytes[8..].try_into().unwrap());
        assert!(seconds >= 0);
        assert!((0..1_000_000_000).contains(&nanos));
        Duration::new(seconds as u64, nanos as u32)
    }

    #[test]
    fn clock_resolution_uses_guest_timer_groups_independently_of_clock_values() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(16, 8).unwrap();
        e.write(p, &[0x7a; 16]).unwrap();
        e.configure_clock(WALL, MONO).unwrap();
        for id in [0, 1, 4, 5, 6, 7] {
            assert_eq!(invoke(&mut e, "clock_getres", id, 0).unwrap(), 0);
            assert!(matches!(
                invoke(&mut e, "clock_getres", id, p),
                Err(Error::Clock(_))
            ));
        }
        assert_eq!(e.read(p, 16).unwrap(), [0x7a; 16]);
        for id in [2, 3] {
            invoke(&mut e, "clock_getres", id, p).unwrap();
            assert_eq!(time(&e, p), Duration::from_nanos(1));
        }
        let fast = Duration::from_nanos(50);
        let slow = Duration::from_millis(4);
        e.configure_clock_resolution(fast, slow).unwrap();
        for (precise, coarse) in [
            (Duration::ZERO, slow),
            (slow, fast),
            (fast, Duration::from_secs(1)),
        ] {
            assert!(matches!(
                e.configure_clock_resolution(precise, coarse),
                Err(Error::Clock(_))
            ));
        }
        for (id, expected) in [
            (0, fast),
            (1, fast),
            (4, fast),
            (5, slow),
            (6, slow),
            (7, fast),
        ] {
            invoke(&mut e, "clock_getres", id, p).unwrap();
            assert_eq!(time(&e, p), expected);
        }
    }

    #[test]
    fn time_returns_realtime_seconds_and_optionally_writes_exactly_one_lp64_time_t() {
        let mut engine = configured_engine();
        set_errno(&mut engine, 77).unwrap();
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        let first = invoke(&mut engine, "time", 0, 0).unwrap();
        let destination = engine.alloc_data(24, 8).unwrap();
        engine.write(destination, &[0xcc; 24]).unwrap();
        let stored = invoke(&mut engine, "time", destination + 3, 0).unwrap();
        assert_eq!(first, WALL.as_secs());
        assert_eq!(stored, WALL.as_secs());
        assert_ne!(first, 0);
        let bytes = engine.read(destination, 24).unwrap();
        assert_eq!(&bytes[..3], &[0xcc; 3]);
        assert_eq!(&bytes[3..11], &stored.to_le_bytes());
        assert_eq!(&bytes[11..], &[0xcc; 13]);
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }
    #[test]
    fn invalid_outputs_set_efault() {
        use unicorn_engine::unicorn_const::Prot;
        let mut e = configured_engine();
        let errno = errno_cell(&e).unwrap();
        let page = 0x7900_0000;
        e.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
        for p in [17, page, u64::MAX] {
            for (name, x, y) in [
                ("time", p, 0),
                ("gettimeofday", p, 0),
                ("clock_gettime", 0, p),
                ("clock_gettime", 0, 0),
            ] {
                set_errno(&mut e, 77).unwrap();
                assert_eq!(invoke(&mut e, name, x, y).unwrap(), u64::MAX);
                assert_eq!(e.read(errno, 4).unwrap(), 14u32.to_le_bytes());
            }
        }
    }
    #[test]
    fn wall_imports_share_explicit_time() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(24, 8).unwrap();
        assert!(supports("gettimeofday"));
        assert_eq!(invoke(&mut e, "gettimeofday", 0, u64::MAX).unwrap(), 0);
        for (name, x, y) in [
            ("time", 0, 0),
            ("gettimeofday", p, 0),
            ("clock_gettime", 0, p),
            ("clock_gettime", 1, p),
        ] {
            assert!(matches!(invoke(&mut e, name, x, y), Err(Error::Clock(_))));
        }
        e.configure_clock(WALL, MONO).unwrap();
        e.write(p, &[0xcc; 24]).unwrap();
        assert_eq!(invoke(&mut e, "gettimeofday", p, u64::MAX).unwrap(), 0);
        let seconds = invoke(&mut e, "time", 0, 0).unwrap();
        assert_eq!(e.read(p, 8).unwrap(), seconds.to_le_bytes());
        assert_eq!(e.read(p + 8, 8).unwrap(), 987_654i64.to_le_bytes());
        assert_eq!(e.read(p + 16, 8).unwrap(), [0xcc; 8]);
        assert_eq!(invoke(&mut e, "clock_gettime", 0, p).unwrap(), 0);
        assert_eq!(time(&e, p), WALL);
        assert_eq!(e.read(p + 16, 8).unwrap(), [0xcc; 8]);
    }
    #[test]
    fn real_arm64_time_import_returns_the_same_seconds_as_the_optional_output() {
        let mut engine = configured_engine();
        let destination = engine.alloc_data(8, 8).unwrap();
        let function = engine.import_stub("time").unwrap();
        engine.uc.reg_write(RegisterARM64::X20, function).unwrap();
        engine
            .uc
            .reg_write(RegisterARM64::X21, destination)
            .unwrap();
        let words = [
            0xa9bf_7bfd,
            0xaa15_03e0,
            0xd63f_0280,
            0xaa00_03f3,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "time.so".into(),
                base,
                size: 32,
            })
            .unwrap();
        let result = engine.uc.reg_read(RegisterARM64::X19).unwrap();
        assert_eq!(result, WALL.as_secs());
        assert_eq!(engine.read(destination, 8).unwrap(), result.to_le_bytes());
    }
    // A short loop can finish within a single Windows accounting tick.
    fn consume_cpu_tick() {
        let start = cpu_now().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while cpu_now().unwrap() == start {
            assert!(std::time::Instant::now() < deadline);
            for i in 0..10_000 {
                std::hint::black_box(i * 11);
            }
        }
    }

    #[test]
    fn cpu_clock_excludes_work_outside_guest_intervals_and_sums_threads() {
        let mut clock = CpuClock::default();
        assert_eq!(clock.read(None).unwrap(), Duration::ZERO);
        // Real host CPU work must not change the inactive guest clock.
        for value in 0..10_000 {
            std::hint::black_box(value * 7);
        }
        assert_eq!(clock.read(None).unwrap(), Duration::ZERO);
        clock.begin(1).unwrap();
        assert!(clock.begin(1).is_err());
        consume_cpu_tick();
        clock.finish().unwrap();
        let first = clock.read(Some(1)).unwrap();
        assert!(first > Duration::ZERO);
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(clock.read(Some(1)).unwrap(), first);
        clock.begin(2).unwrap();
        consume_cpu_tick();
        clock.finish().unwrap();
        let second = clock.read(Some(2)).unwrap();
        assert!(second > Duration::ZERO);
        assert_eq!(clock.read(Some(1)).unwrap(), first);
        assert_eq!(clock.read(None).unwrap(), first + second);
    }

    #[test]
    fn cpu_clock_syscalls_use_guest_totals_and_close_failed_invocations() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine
            .cpu_clock
            .totals
            .insert(1, Duration::new(1, 999_999_999));
        engine.cpu_clock.totals.insert(2, Duration::new(2, 2));
        invoke(&mut engine, "clock_gettime", 2, pointer).unwrap();
        assert_eq!(time(&engine, pointer), Duration::new(4, 1));
        invoke(&mut engine, "clock_gettime", 3, pointer).unwrap();
        assert_eq!(time(&engine, pointer), Duration::new(1, 999_999_999));
        invoke(&mut engine, "clock_getres", 2, pointer).unwrap();
        assert!(time(&engine, pointer) > Duration::ZERO);
        let before = engine.cpu_clock.read(None).unwrap();
        let base = engine.words_stub(&[0xd420_0000]).unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "trap.so".into(),
            base,
            size: 4,
        };
        assert!(matches!(
            engine.run_onload(&module),
            Err(Error::Execution { .. })
        ));
        assert!(engine.cpu_clock.active.is_none());
        let after = engine.cpu_clock.read(None).unwrap();
        #[cfg(windows)]
        assert!(after >= before); // A trap can finish within one accounting tick.
        #[cfg(not(windows))]
        assert!(after > before);
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(engine.cpu_clock.read(None).unwrap(), after);
        assert!(matches!(
            engine.run_onload_with_budget(&module, 0),
            Err(Error::Timeout(0))
        ));
        assert!(engine.cpu_clock.active.is_none());
    }

    #[test]
    fn wall_adjustments_do_not_regress_monotonic_clocks() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(24, 8).unwrap();
        engine.write(pointer + 16, &[0xa5; 8]).unwrap();
        assert_eq!(invoke(&mut engine, "clock_gettime", 0, pointer).unwrap(), 0);
        let actual = time(&engine, pointer);
        assert_eq!(actual, WALL);
        for id in [1, 4, 6, 7] {
            assert_eq!(
                invoke(&mut engine, "clock_gettime", id, pointer).unwrap(),
                0
            );
            let first = time(&engine, pointer);
            assert!(!first.is_zero());
            invoke(&mut engine, "clock_gettime", id, pointer).unwrap();
            assert!(time(&engine, pointer) >= first);
        }
        invoke(&mut engine, "clock_gettime", 1, pointer).unwrap();
        let earlier = time(&engine, pointer);
        engine.configure_clock(Duration::ZERO, MONO).unwrap();
        assert!(engine.configure_clock(WALL, Duration::ZERO).is_err());
        invoke(&mut engine, "clock_gettime", 0, pointer).unwrap();
        assert_eq!(time(&engine, pointer), Duration::ZERO);
        invoke(&mut engine, "clock_gettime", 1, pointer).unwrap();
        assert_eq!(time(&engine, pointer), earlier);
        engine
            .configure_clock(WALL, MONO + Duration::from_nanos(1))
            .unwrap();
        invoke(&mut engine, "clock_gettime", 1, pointer).unwrap();
        assert!(time(&engine, pointer) > earlier);
        invoke(&mut engine, "clock_getres", 1, pointer).unwrap();
        assert!(!time(&engine, pointer).is_zero());
        assert_eq!(invoke(&mut engine, "clock_getres", 1, 0).unwrap(), 0);
        assert_eq!(engine.read(pointer + 16, 8).unwrap(), [0xa5; 8]);
    }

    #[test]
    fn errno_is_thread_local_and_success_preserves_it() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine.write(pointer, &[0x55; 16]).unwrap();
        assert_eq!(
            invoke(&mut engine, "clock_gettime", i32::MAX as u64, pointer).unwrap(),
            u64::MAX
        );
        let errno = invoke(&mut engine, "__errno", 0, 0).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 22_u32.to_le_bytes());
        assert_eq!(engine.read(pointer, 16).unwrap(), [0x55; 16]);
        invoke(&mut engine, "clock_gettime", 0, pointer).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 22_u32.to_le_bytes());
        crate::tls::install_test_context(&mut engine, 2);
        let other = invoke(&mut engine, "__errno", 0, 0).unwrap();
        assert_ne!(errno, other);
        assert_eq!(engine.read(other, 4).unwrap(), [0; 4]);
        assert!(matches!(
            invoke(&mut engine, "clock_gettime", 8, pointer),
            Err(Error::UnsupportedImport(_))
        ));
    }

    #[test]
    fn clock_imports_decode_signed_clockid_from_w0_only() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(16, 8).unwrap();
        let errno = errno_cell(&engine).unwrap();
        let upper = 0xa55a_1234_0000_0000_u64;
        for name in ["clock_gettime", "clock_getres"] {
            set_errno(&mut engine, 77).unwrap();
            engine.write(pointer, &[0x55; 16]).unwrap();
            assert_eq!(invoke(&mut engine, name, upper | 1, pointer).unwrap(), 0);
            assert!(!time(&engine, pointer).is_zero());
            assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());

            let previous = engine.read(pointer, 16).unwrap();
            assert_eq!(
                invoke(&mut engine, name, upper | 0x0a, pointer).unwrap(),
                u64::MAX
            );
            assert_eq!(engine.read(errno, 4).unwrap(), 22_u32.to_le_bytes());

            // A negative clockid_t still selects the unsupported dynamic clock path.
            assert!(matches!(
                invoke(&mut engine, name, 0x1234_5678_ffff_fffa, pointer),
                Err(Error::UnsupportedImport(message)) if message == format!("{name}(clockid=-6)")
            ));
            assert_eq!(engine.read(pointer, 16).unwrap(), previous);
        }
    }

    #[test]
    fn retired_sgi_clock_returns_einval_before_accessing_output() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(16, 8).unwrap();
        engine.write(pointer, &[0x55; 16]).unwrap();
        let errno = errno_cell(&engine).unwrap();
        for name in ["clock_gettime", "clock_getres"] {
            for address in [pointer, 0, u64::MAX] {
                set_errno(&mut engine, 77).unwrap();
                assert_eq!(invoke(&mut engine, name, 10, address).unwrap(), u64::MAX);
                assert_eq!(engine.read(errno, 4).unwrap(), 22_u32.to_le_bytes());
                assert_eq!(engine.read(pointer, 16).unwrap(), [0x55; 16]);
            }
        }
    }

    #[test]
    fn invalid_destination_sets_efault_without_partial_writes() {
        let mut engine = configured_engine();
        let end = TLS_BASE - 24 + TLS_SIZE - 8;
        engine.write(end, &[0x77; 8]).unwrap();
        assert_eq!(
            invoke(&mut engine, "clock_gettime", 1, end).unwrap(),
            u64::MAX
        );
        assert_eq!(engine.read(end, 8).unwrap(), [0x77; 8]);
        let errno = invoke(&mut engine, "__errno", 0, 0).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 14_u32.to_le_bytes());
    }

    #[test]
    fn clock_output_checks_write_permissions_without_requiring_read_permissions() {
        use unicorn_engine::unicorn_const::Prot;
        let mut engine = configured_engine();
        let base = 0x7900_0000;
        engine.uc.mem_map(base, crate::PAGE, Prot::WRITE).unwrap();
        engine
            .uc
            .mem_map(base + crate::PAGE, crate::PAGE, Prot::READ)
            .unwrap();
        engine
            .uc
            .mem_map(base + 2 * crate::PAGE, crate::PAGE, Prot::NONE)
            .unwrap();
        assert_eq!(invoke(&mut engine, "clock_getres", 0, base).unwrap(), 0);
        for bad in [base + crate::PAGE, base + 2 * crate::PAGE, u64::MAX - 7] {
            assert_eq!(
                invoke(&mut engine, "clock_gettime", 0, bad).unwrap(),
                u64::MAX
            );
        }
        assert_eq!(engine.read(base + crate::PAGE, 16).unwrap(), [0; 16]);
        assert_eq!(
            engine
                .uc
                .mem_read_as_vec(base + 2 * crate::PAGE, 16)
                .unwrap(),
            [0; 16]
        );
    }

    #[test]
    fn guest_clock_import_dispatch_writes_timespec() {
        let mut engine = configured_engine();
        let pointer = engine.alloc_data(16, 8).unwrap();
        let clock = engine.import_stub("clock_gettime").unwrap();
        engine.uc.reg_write(RegisterARM64::X19, pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X20, clock).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xd280_0020, // save LR; mov x0,#1
            0xaa13_03e1,
            0xd63f_0280, // mov x1,x19; blr x20
            0xd280_00c0,
            0xf2a0_0020, // JNI 1.6
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "clock.so".into(),
                base,
                size: 32,
            })
            .unwrap();
        assert!(!time(&engine, pointer).is_zero());
    }
}
