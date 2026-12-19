//! Android 16 ActiveServices.java:1519–1524, atoms.proto:264,7020–7033,
//! `java_writer.cpp:109–166,259–271` and StatsLog.java:77,484–487.
use super::{invalid, start::unsupported, Engine, Error};
use crate::{java::system_clock, service_start::ServiceStateWrite};

const ATOM: u32 = 99;
const QUEUE_LIMIT: u32 = 4800; // stats_buffer_writer_queue_impl.h:28
const MAX_PUSH: usize = 4068 - 4; // StatsEvent.java:237–241

// StatsEvent.java:368–401,426–441,461–487,718–731,762–830,902–907,
// 967–1008. Six fields including elapsed realtime and the atom ID.
// The two strings have 4-byte byte lengths and no terminating NUL.
fn encode(ns: u64, uid: u32, package: &str, service: &str) -> Vec<u8> {
    const FIXED: usize = 39;
    let size = FIXED
        .saturating_add(package.len())
        .saturating_add(service.len());
    let errors = u32::from(ns == 0) | (u32::from(size > MAX_PUSH) << 2);
    let mut bytes = Vec::with_capacity(if errors == 0 { size } else { 21 });
    bytes.extend([7, if errors == 0 { 6 } else { 3 }, 1]);
    bytes.extend(ns.to_le_bytes());
    bytes.push(0);
    bytes.extend(ATOM.to_le_bytes());
    if errors != 0 {
        bytes.push(15);
        bytes.extend(errors.to_le_bytes());
        return bytes;
    }
    bytes.push(0x10); // One annotation on the int32 field.
    bytes.extend(uid.to_le_bytes());
    bytes.extend([1, 5, 1]); // ANNOTATION_ID_IS_UID, TYPE_BOOLEAN, true.
    for s in [package, service] {
        bytes.push(2);
        bytes.extend((s.len() as u32).to_le_bytes());
        bytes.extend_from_slice(s.as_bytes());
    }
    bytes.push(0);
    bytes.extend(1i32.to_le_bytes()); // START
    bytes
}

// android_util_StatsLog.cpp:27–45, stats_buffer_writer.cpp:74–87,
// stats_buffer_writer_queue.cpp:45–83,154–171. Atom 99 from system_server
// always uses its asynchronous queue, irrespective of the app's UID.
// Capture this pending request's queue entry. No socket worker runs here.
pub(super) fn write_start(e: &mut Engine) -> Result<(), Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let depth = policy.statsd_queue_depth.ok_or_else(|| {
        unsupported("FrameworkStatsLog.write(SERVICE_STATE_CHANGED) statsd queue depth")
    })?;
    if depth > QUEUE_LIMIT {
        return Err(Error::DeviceProfile(
            "statsd queue depth exceeds 4800".into(),
        ));
    }
    let now = system_clock::sample_engine(e, "elapsedRealtimeNanos")?;
    let bytes = encode(
        now,
        policy.caller.uid,
        &policy.caller.package,
        &policy.service,
    );
    let outcome = if depth == QUEUE_LIMIT {
        // statsd_writer.cpp:168–174 and stats_socket_loss_reporter.cpp:44–78.
        // Record one drop for (queue overflow, 99). JNI returns void.
        ServiceStateWrite::Dropped {
            atom_id: ATOM,
            error: 1,
            elapsed_realtime_ns: system_clock::sample_engine(e, "elapsedRealtimeNanos")?,
        }
    } else {
        ServiceStateWrite::Queued {
            atom_id: ATOM,
            payload: bytes,
            depth_after: depth + 1,
        }
    };
    let pending = e
        .java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .filter(|p| p.statsd.is_none() && p.stats.as_ref().is_some_and(|s| s.started.is_some()))
        .ok_or_else(invalid)?;
    pending.statsd = Some(outcome);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stats_event_serializes_uid_annotation_utf8_and_state_in_order() {
        assert_eq!(
            encode(1, 10000, "ab", "é"),
            [
                7, 6, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 99, 0, 0, 0, 16, 16, 39, 0, 0, 1, 5, 1, 2, 2,
                0, 0, 0, b'a', b'b', 2, 2, 0, 0, 0, 0xc3, 0xa9, 0, 1, 0, 0, 0,
            ]
        );
    }
    #[test]
    fn pooled_payload_overflow_and_zero_timestamp_replace_fields_with_error_mask() {
        let full = "x".repeat(MAX_PUSH - 40);
        assert_eq!(encode(1, 10000, "a", &full).len(), MAX_PUSH);
        for (ns, pkg, mask) in [(0, "a", 1), (1, "ab", 4), (0, "ab", 5)] {
            let b = encode(ns, 10000, pkg, &full);
            assert_eq!(b.len(), 21);
            assert_eq!(&b[..3], &[7, 3, 1]);
            assert_eq!(&b[11..], &[0, 99, 0, 0, 0, 15, mask, 0, 0, 0]);
        }
    }
}
