//! Android 16 ActiveServices.java:1519–1525, BatteryStatsService.java:
//! 367–369,3838–3849. Work goes to the dedicated system handler, not
//! the application looper. This local model admits a single first start.
use super::{invalid, start::unsupported, Engine, Error};
use crate::{
    java::system_clock,
    service_start::{BatteryStart, BatteryStatsHandler, BatteryTimeBase, RunningBatteryService},
};

pub(super) fn note_start_running(e: &mut Engine) -> Result<(), Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let Some(BatteryStatsHandler::Idle {}) = policy.battery_stats_handler else {
        return Err(unsupported(
            "BatteryStatsService.noteServiceStartRunning with an idle battery stats handler",
        ));
    };
    // Handler.java:438–440,705–709. Post samples the queue deadline
    // independently after the callback has captured both clocks.
    let work = BatteryStart {
        uid: policy.caller.uid,
        package: policy.caller.package.clone(),
        service: policy.service.clone(),
        elapsed_realtime_ms: system_clock::sample_engine(e, "elapsedRealtime")?,
        uptime_ms: system_clock::sample_engine(e, "uptimeMillis")?,
        when_ms: system_clock::sample_engine(e, "uptimeMillis")?,
    };
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .filter(|p| p.statsd.is_some() && p.battery_start.is_none())
        .ok_or_else(invalid)?;
    pending.battery_start = Some(work);
    Ok(())
}

// BatteryStatsImpl.java:2438–2444,10800–10805,15526–15528. TimeBase
// receives the uptime captured by the poster, even after a delayed dispatch.
fn battery_uptime(base: BatteryTimeBase, uptime_ms: u64) -> Result<i64, Error> {
    if base.past_uptime_us < 0 || base.running_since_uptime_us.is_some_and(|start| start < 0) {
        return Err(Error::DeviceProfile("negative battery time base".into()));
    }
    let current = base.running_since_uptime_us.map_or(0, |start| {
        (uptime_ms as i64).wrapping_mul(1000).wrapping_sub(start)
    });
    Ok(base.past_uptime_us.wrapping_add(current) / 1000)
}

impl Engine {
    /// Dispatch at most one due battery service callback using the supplied
    /// system-server time base. The application looper remains untouched.
    pub fn dispatch_battery_service_start(&mut self, base: BatteryTimeBase) -> Result<bool, Error> {
        let Some(work) = self
            .pending_service_start()
            .and_then(|p| p.battery_start.as_ref())
        else {
            return Ok(false);
        };
        if system_clock::sample_engine(self, "uptimeMillis")? < work.when_ms {
            return Ok(false);
        }
        let running_since_ms = battery_uptime(base, work.uptime_ms)?;
        let local = self
            .java_methods
            .local_activity
            .as_mut()
            .ok_or_else(invalid)?;
        // BatteryStatsImpl.java:4665–4670,11049–11057,15829–15833. Local
        // starts are limited to an ordinary non-isolated application UID.
        // Only the first service creation is modeled, with no saved stats.
        if local.battery_running.is_some() {
            return Err(unsupported("existing battery service statistics"));
        }
        let source = local
            .pending
            .as_mut()
            .and_then(|p| p.battery_start.take())
            .ok_or_else(invalid)?;
        local.battery_running = Some(RunningBatteryService {
            source,
            starts: 1,
            running_since_ms,
        });
        Ok(true)
    }

    /// Snapshot of the first service whose on-battery interval has started.
    pub fn running_battery_service(&self) -> Option<&RunningBatteryService> {
        self.java_methods
            .local_activity
            .as_ref()?
            .battery_running
            .as_ref()
    }
}
