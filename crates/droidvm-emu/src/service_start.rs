//! Android 16 single-process `ActiveServices` inputs and pending state.
//! This is an in-memory service request, without a delivered service token.
use crate::broadcast::registry::Process;

/// Effective `checkOpNoThrow` result for `OP_START_FOREGROUND`.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartOp {
    Allowed,
    Default,
    Ignored,
    Errored,
}

/// Explicit guest process and UID snapshot at the time of the call.
/// States use `ActivityManager.PROCESS_STATE_*` values.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallerState {
    pub uid: u32,
    pub package: String,
    pub process_state: i32,
    pub uid_state: i32,
    pub uid_active: bool,
    pub background_sched_group: bool,
    pub user_exists: bool,
}

/// Inputs scoped to one installed service in the bound package. No
/// application permission, notification or FGS type grant is implied.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartPolicy {
    pub caller: CallerState,
    pub service: String,
    pub alias_count: u32,
    pub intent_firewall_service_rules: u32,
    pub start_foreground_op: StartOp,
    pub package_frozen: bool,
    pub permissions_review_required: bool,
}

/// ServiceRecord.java:502–535,585,1553–1560. Only the first request for
/// a new service is supported. Caller process and package names coincide.
#[derive(Clone, Debug)]
pub struct PendingStart {
    pub service: String,
    pub service_info: u64,
    pub last_activity_uptime_ms: u64,
    pub start_requested: bool,
    pub foreground_required: bool,
    pub delayed_stop: bool,
    pub item: StartItem,
}

/// The original Intent is local and has no grant-bearing data or clip.
#[derive(Clone, Debug)]
pub struct StartItem {
    pub id: i32,
    pub intent: u64,
    pub caller: Process,
    pub calling_process_state: i32,
    pub task_removed: bool,
    pub delivery_count: i32,
    pub done_executing_count: i32,
    pub delivered_time: u64,
}
