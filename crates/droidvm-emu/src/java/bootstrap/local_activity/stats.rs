//! Android 16 ServiceRecord.java:1174–1187, ProcessStatsService.java:171–177,
//! 183–199,223–225 and ProcessStats.java:130–139,1482–1495. A fresh,
//! single-package process owns at most one service here.
use super::{invalid, Engine, Error, Value};
use crate::java::system_clock;
use crate::service_start::{AccountingPeriod, MemoryPressure, ProcessMemory, ServiceStats};

fn factor(state: ProcessMemory) -> i32 {
    let ProcessMemory::Measured {
        pressure,
        screen_on,
    } = state
    else {
        // Explicit STATE_NOTHING, not a missing guest input.
        return 0;
    };
    let level = match pressure {
        MemoryPressure::Normal => 0,
        MemoryPressure::Moderate => 1,
        MemoryPressure::Low => 2,
        MemoryPressure::Critical => 3,
    };
    level + if screen_on { 4 } else { 0 }
}

pub(super) fn record(e: &mut Engine, app: u64) -> Result<(), Error> {
    const INFO: &str = "android/content/pm/ApplicationInfo";
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let memory = policy.process_memory.ok_or_else(|| {
        Error::DeviceProfile("missing guest process stats memory factor after pendingStarts".into())
    })?;
    // ScanPackageUtils.java:924–945 clears FLAG_PERSISTENT (ApplicationInfo.java:213)
    // for ordinary app installs. A changed guest field cannot skip the tracker.
    let fields = &e
        .java_instances
        .values
        .get(&app)
        .ok_or_else(invalid)?
        .fields;
    let Some(&Value::Int(flags)) = fields.get(&(INFO.into(), "flags".into(), "I".into())) else {
        return Err(invalid());
    };
    let Some(&Value::Long(version_code)) =
        fields.get(&(INFO.into(), "longVersionCode".into(), "J".into()))
    else {
        return Err(invalid());
    };
    let version = e
        .java_methods
        .archive
        .as_ref()
        .ok_or_else(invalid)?
        .application_version()?;
    if flags & (1 << 3) != 0 || version_code as u64 != version.long_version_code {
        return Err(invalid());
    }
    // ServiceState.java:122–127,283–297,373–389, ProcessState.java:538–548.
    // First owner, no prior running/foreground interval. Both transitions
    // share a single new uptime reading, separate from lastActivity.
    let period = AccountingPeriod {
        count: 1,
        memory_factor: factor(memory),
        since_uptime_ms: system_clock::sample_engine(e, "uptimeMillis")?,
    };
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|local| local.pending.as_mut())
        .filter(|p| p.stats.is_none() && p.foreground_required)
        .ok_or_else(invalid)?;
    pending.stats = Some(ServiceStats {
        version_code,
        process_active_services: 1,
        process_started_services: 0,
        started: None,
        foreground: period,
        running: period,
    });
    Ok(())
}

// ActiveServices.java:1225–1244,1307–1309,1510–1517. The result mode
// of startOperation is ignored, but it must have returned. getTracker()
// reuses the owner established before AppOps (ServiceRecord.java:1174–1177).
pub(super) fn set_started(e: &mut Engine) -> Result<(), Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let memory = local
        .policy
        .as_ref()
        .and_then(|p| p.process_memory)
        .ok_or_else(invalid)?;
    let now = system_clock::sample_engine(e, "uptimeMillis")?;
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|local| local.pending.as_mut())
        .filter(|p| p.operation.is_some() && p.start_requested && p.foreground_required)
        .ok_or_else(invalid)?;
    let stats = pending.stats.as_mut().ok_or_else(invalid)?;
    start_period(stats, factor(memory), now)?;
    pending.call_start = false;
    Ok(())
}

// ServiceState.java:283–335. Only the first start of a single-package
// service in the active TOP process is supported. The process already
// has a non-NOTHING state, so incStartedServices only increments its
// counter (ProcessState.java:87,456–465,567–580,689–712). updateRunning
// keeps the original interval when the memory factor is unchanged.
fn start_period(stats: &mut ServiceStats, memory_factor: i32, now: u64) -> Result<(), Error> {
    if stats.started.is_some()
        || stats.process_started_services != 0
        || stats.running.memory_factor != memory_factor
        || stats.foreground.memory_factor != memory_factor
    {
        return Err(invalid());
    }
    stats.started = Some(AccountingPeriod {
        count: 1,
        memory_factor,
        since_uptime_ms: now,
    });
    stats.process_started_services += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starting_an_already_running_tracker_keeps_the_first_interval() {
        let active = AccountingPeriod {
            count: 1,
            memory_factor: 5,
            since_uptime_ms: 10,
        };
        let mut stats = ServiceStats {
            version_code: 7,
            process_active_services: 1,
            process_started_services: 0,
            started: None,
            foreground: active,
            running: active,
        };
        assert!(start_period(&mut stats, 6, 20).is_err());
        assert!(stats.started.is_none());
        start_period(&mut stats, 5, 21).unwrap();
        assert!(start_period(&mut stats, 5, 25).is_err());
        assert_eq!(stats.process_started_services, 1);
        assert_eq!(stats.started.unwrap().since_uptime_ms, 21);
        for period in [stats.foreground, stats.running] {
            assert_eq!(period.since_uptime_ms, 10);
            assert_eq!(period.count, 1);
        }
    }

    #[test]
    fn memory_factor_has_distinct_screen_buckets() {
        assert_eq!(factor(ProcessMemory::Unset {}), 0);
        for (i, pressure) in [
            MemoryPressure::Normal,
            MemoryPressure::Moderate,
            MemoryPressure::Low,
            MemoryPressure::Critical,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                factor(ProcessMemory::Measured {
                    pressure,
                    screen_on: false
                }),
                i as i32
            );
            assert_eq!(
                factor(ProcessMemory::Measured {
                    pressure,
                    screen_on: true
                }),
                i as i32 + 4
            );
        }
    }
}
