//! Android 16 ActiveServices.java:1234–1237 calls with startIfModeDefault,
//! no attribution or async collection and discards the returned mode.
//! AppOpsManager.java:10061–10073 uses one system-side client. There is
//! only one pending start in this VM, so the sole event belongs to it.
use super::{invalid, start::unsupported, Engine, Error};
use crate::java::system_clock;
use crate::service_start::{ForegroundOperation, OperationOutcome, StartOp, StartOperationPolicy};

// AppOpsService.java:2931–2935,3866–3927,4060–4194. The local binding
// verifies this regular app's UID and package. For OP_START_FOREGROUND
// the *platform* default mode is ALLOWED (AppOpsManager.java:3055–3057),
// distinct from MODE_DEFAULT. No conditional foreground modes are accepted.
fn event(e: &Engine, input: StartOperationPolicy) -> Result<ForegroundOperation, Error> {
    if input.uid_state != 200 {
        return Err(unsupported("AppOps UID_STATE_TOP (200)"));
    }
    if input.active_watchers != 0 || input.started_watchers != 0 {
        return Err(unsupported("AppOps watcher delivery"));
    }
    if input.unfinished_starts != 0 {
        return Err(unsupported("AppOps accounting for pre-existing events"));
    }
    let mode = match input.uid_mode {
        StartOp::Allowed => input.package_mode,
        other => other,
    };
    // AttributedOp.java:163–189,209–262. Pausing is not a rejection.
    // Only in-progress events get an elapsed time for later finishing.
    let wall_time_ms = system_clock::sample_engine(e, "currentTimeMillis")?;
    let outcome = match mode {
        StartOp::Ignored | StartOp::Errored => OperationOutcome::Rejected { mode },
        StartOp::Default | StartOp::Allowed => {
            let elapsed_realtime_ms = system_clock::sample_engine(e, "elapsedRealtime")?;
            if input.restricted {
                OperationOutcome::Paused {
                    elapsed_realtime_ms,
                }
            } else {
                OperationOutcome::Started {
                    elapsed_realtime_ms,
                }
            }
        }
    };
    Ok(ForegroundOperation {
        uid_state: input.uid_state,
        wall_time_ms,
        outcome,
    })
}

pub(super) fn start(e: &mut Engine) -> Result<(), Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let input = policy.start_operation.ok_or_else(|| {
        unsupported("AppOps.startOperation after pendingStarts and process stats")
    })?;
    let op = event(e, input)?;
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|local| local.pending.as_mut())
        .filter(|p| p.stats.is_some() && p.foreground_required && p.operation.is_none())
        .ok_or_else(invalid)?;
    pending.operation = Some(op);
    Ok(())
}
