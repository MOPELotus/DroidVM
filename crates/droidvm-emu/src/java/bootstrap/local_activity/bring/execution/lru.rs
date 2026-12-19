//! Android 16 ActiveServices.java:6059 and ActivityManagerService.java:2867–2870
//! pass activityChange=false, client=null. The only listed process is the
//! verified service host with a live PID, and has no other process dependencies.
use super::{system_clock, Engine, Error};
use crate::service_start::ServiceLru;

pub(super) fn update(e: &Engine, mut state: ServiceLru) -> Result<ServiceLru, Error> {
    // ProcessList.java:482–495,3910–3955. A TOP process need not have
    // activities. Android 16 still hard-codes hasService=false here.
    if state.service_start > state.activity_start || state.activity_start > 1 {
        return Err(Error::DeviceProfile(
            "invalid single-process LRU boundaries".into(),
        ));
    }
    if state.has_activity {
        return Ok(state);
    }
    state.sequence = state.sequence.wrapping_add(1);
    state.last_activity_uptime_ms = system_clock::sample_engine(e, "uptimeMillis")?;
    if state.service_start == 1 {
        // Already top of the other-process partition. The global sequence
        // advances, but ProcessRecord.setLruSeq is not reached.
        return Ok(state);
    }
    // ProcessList.java:3957–3963,4000–4016,4074–4102. The nonpersistent
    // process was in a different partition. Remove index zero then insert
    // at the start of the service partition, advancing both boundaries.
    state.activity_start = 1;
    state.service_start = 1;
    state.process_sequence = state.sequence;
    Ok(state)
}
