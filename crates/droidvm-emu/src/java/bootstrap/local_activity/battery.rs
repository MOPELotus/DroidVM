//! Android 16 ActiveServices.java:1519–1525, BatteryStatsService.java:
//! 367–369,3838–3849. Work goes to the dedicated system handler, not
//! the application looper. This local model admits a single first start.
use super::{invalid, start::unsupported, Engine, Error};
use crate::{
    java::system_clock,
    service_start::{BatteryStart, BatteryStatsHandler},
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
