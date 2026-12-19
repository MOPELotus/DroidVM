//! Android 16 ActiveServices.java:6038–6059,5146–5226,7721–7729.
//! Only the first ordinary service of the already verified TOP process.
mod lru;
use super::{invalid, system_clock, unsupported, Engine, Error};
use crate::service_start::{AccountingPeriod, CreateExecution, ServiceTimeout};

pub(super) fn start(e: &mut Engine) -> Result<u64, Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let input = policy
        .service_execution
        .ok_or_else(|| unsupported("realStartServiceLocked execution inputs"))?;
    if input.host_killed {
        return Err(unsupported("killed service process"));
    }
    let process_state = policy.caller.process_state;
    // ServiceRecord.java:1213–1279, ProcessStateController.java:524–525,
    // 560–561. No previous host, pending group, bindings or privileges.
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .filter(|p| p.host.is_none() && p.execution.is_none())
        .ok_or_else(invalid)?;
    let host = pending
        .bring_up
        .as_ref()
        .and_then(|s| s.candidate.clone())
        .ok_or_else(invalid)?;
    if host.thread == 0 || host != pending.item.caller {
        return Err(invalid());
    }
    pending.host = Some(host);
    let now = system_clock::sample_engine(e, "uptimeMillis")?;
    let since = system_clock::sample_engine(e, "uptimeMillis")?;

    // ProcessServiceRecord.java:429–447,578–607, WindowProcessController.java:
    // 1969–1973. The first service is unbound and has no permission. Its
    // hosting and executing sets each contain only this record. The running
    // interval stays open (ServiceState.java:355–389, same memory factor).
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .ok_or_else(invalid)?;
    let stats = pending
        .stats
        .as_ref()
        .filter(|s| s.started.is_some() && s.process_started_services == 1)
        .ok_or_else(invalid)?;
    pending.last_activity_uptime_ms = now;
    pending.execution = Some(CreateExecution {
        process_state_on_request: process_state,
        restart_uptime_ms: now,
        executing: AccountingPeriod {
            count: 1,
            memory_factor: stats.running.memory_factor,
            since_uptime_ms: since,
        },
        execute_fg: true,
        timeout: None,
        execute_nesting: 0,
        executing_start_ms: None,
        lru: None,
    });

    // Legacy policy (ActiveServices.java:317,1529–1535) never skips this
    // first timeout. The process is a third-party app, not system_server.
    if input.anr_timer_service {
        return Err(unsupported("native AnrTimer.start for service execution"));
    }
    if !input.activity_handler_idle {
        return Err(unsupported("non-idle activity manager handler"));
    }
    // ActivityManagerConstants.java:327,603, AnrTimer.java:469–471,721–724,
    // ActivityManagerService.java:1535. Java int multiplication precedes
    // widening. A negative timeout is clamped to zero.
    let delay = 20_000_i32
        .wrapping_mul(e.hardware_timeout_multiplier()?)
        .max(0);
    let when = system_clock::sample_engine(e, "uptimeMillis")? + delay as u64;
    let start = system_clock::sample_engine(e, "uptimeMillis")?;
    let execution = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .and_then(|p| p.execution.as_mut())
        .ok_or_else(invalid)?;
    execution.timeout = Some(ServiceTimeout {
        what: 12,
        when_ms: when,
    });
    execution.execute_nesting = 1;
    execution.executing_start_ms = Some(start);
    let snapshot = input
        .lru
        .ok_or_else(|| unsupported("updateLruProcessLocked after service execution timeout"))?;
    let updated = lru::update(e, snapshot)?;
    let execution = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .and_then(|p| p.execution.as_mut())
        .ok_or_else(invalid)?;
    execution.lru = Some(updated);
    Err(unsupported(
        "updateServiceForegroundLocked after process LRU update",
    ))
}
