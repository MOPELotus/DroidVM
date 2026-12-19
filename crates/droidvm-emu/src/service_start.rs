//! Android 16 single-process `ActiveServices` inputs and pending state.
//! This is an in-memory service request, without a delivered service token.
use crate::broadcast::registry::Process;

/// Non-conditional mode for `OP_START_FOREGROUND`.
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
    pub process_memory: Option<ProcessMemory>,
    pub start_operation: Option<StartOperationPolicy>,
    /// Number of pending system-server statsd commands immediately before enqueue.
    pub statsd_queue_depth: Option<u32>,
    pub battery_stats_handler: Option<BatteryStatsHandler>,
    /// Membership in the service user controller started-user map.
    pub user_started: Option<bool>,
    pub component_use: Option<ComponentUse>,
    /// ProcessRecord.mPendingFinishAttach at the service lookup.
    pub pending_finish_attach: Option<bool>,
    pub service_execution: Option<ExecutionPolicy>,
}

/// ServiceRecord.java:502–535,585,1553–1560. Only the first request for
/// a new service is supported. Caller process and package names coincide.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Mirrors independent ServiceRecord fields"
)]
pub struct PendingStart {
    pub service: String,
    pub service_info: u64,
    pub last_activity_uptime_ms: u64,
    pub start_requested: bool,
    pub foreground_required: bool,
    pub delayed_stop: bool,
    pub call_start: bool,
    pub stats: Option<ServiceStats>,
    pub operation: Option<ForegroundOperation>,
    pub statsd: Option<ServiceStateWrite>,
    pub battery_start: Option<BatteryStart>,
    /// The service host is assigned during realStartServiceLocked.
    pub host: Option<Process>,
    pub execution: Option<CreateExecution>,
    pub bring_up: Option<BringUp>,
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

/// Initial procstats state for the first service in this process. An
/// explicit unset factor has the platform's `getMemFactorLocked` fallback.
/// Omitting this input leaves the request pending before accounting.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessMemory {
    Unset {},
    Measured {
        pressure: MemoryPressure,
        screen_on: bool,
    },
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryPressure {
    Normal,
    Moderate,
    Low,
    Critical,
}

/// Procstats ownership and counters. The owning pending start supplies
/// the service class, the UID, and the shared process/package name.
/// The counters describe accounting and do not imply callback delivery.
#[derive(Clone, Debug)]
pub struct ServiceStats {
    pub version_code: i64,
    pub process_active_services: i32,
    pub process_started_services: i32,
    pub started: Option<AccountingPeriod>,
    pub foreground: AccountingPeriod,
    pub running: AccountingPeriod,
}

#[derive(Clone, Copy, Debug)]
pub struct AccountingPeriod {
    pub count: i32,
    pub memory_factor: i32,
    pub since_uptime_ms: u64,
}

/// Independent service-side policy snapshot at `startOperation`, after the
/// earlier `checkOpNoThrow`. Restricted is the effective restriction after
/// bypass checks. Watcher counts refer to matching callbacks only.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartOperationPolicy {
    pub uid_mode: StartOp,
    pub package_mode: StartOp,
    pub restricted: bool,
    /// `AppOpsManager.UID_STATE_*` (200 for TOP at the time of the call).
    pub uid_state: i32,
    pub active_watchers: u32,
    pub started_watchers: u32,
    pub unfinished_starts: u32,
}

/// One local `OP_START_FOREGROUND` event. The pending start owns the exact
/// package and UID. Only self attribution on the default device with no tag,
/// proxy or chain is represented. No guest application token is involved.
#[derive(Clone, Copy, Debug)]
pub struct ForegroundOperation {
    pub uid_state: i32,
    pub wall_time_ms: u64,
    pub outcome: OperationOutcome,
}

/// Started and paused each have one unfinished start on the service
/// manager's singleton client. Only started counts as an access. A rejection
/// records one reject event and has no in-progress entry.
#[derive(Clone, Copy, Debug)]
pub enum OperationOutcome {
    Started { elapsed_realtime_ms: u64 },
    Paused { elapsed_realtime_ms: u64 },
    Rejected { mode: StartOp },
}

/// Outcome of the first system-server statsd enqueue. A queued command owns
/// the exact bytes copied by libstatssocket, prior to any socket transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceStateWrite {
    Queued {
        atom_id: u32,
        payload: Vec<u8>,
        depth_after: u32,
    },
    Dropped {
        atom_id: u32,
        error: i32,
        elapsed_realtime_ns: u64,
    },
}

/// On-battery time base at callback execution, in microseconds.
/// A stopped time base has no current running interval.
#[derive(Clone, Copy, Debug)]
pub struct BatteryTimeBase {
    pub past_uptime_us: i64,
    pub running_since_uptime_us: Option<i64>,
}

/// First active service in a fresh, regular application UID's battery stats.
#[derive(Clone, Debug)]
pub struct RunningBatteryService {
    pub source: BatteryStart,
    pub starts: i32,
    pub running_since_ms: i64,
}

/// Idle denotes a live system-server Handler with no outstanding work.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum BatteryStatsHandler {
    Idle {},
}

/// The first service callback on the dedicated batterystats-handler queue.
#[derive(Clone, Debug)]
pub struct BatteryStart {
    pub uid: u32,
    pub package: String,
    pub service: String,
    pub elapsed_realtime_ms: u64,
    pub uptime_ms: u64,
    pub when_ms: u64,
}

/// Snapshot taken before package unstop or host attachment.
#[derive(Clone, Debug)]
pub struct BringUp {
    pub was_stopped: bool,
    pub first_launch: bool,
    pub start_elapsed_ns: Option<u64>,
    pub hibernation_check: Option<HibernationCheck>,
    /// Existing candidate selected by UID and process name, before attachment.
    pub candidate: Option<Process>,
}

/// Current installed package user state, independent of cached application flags.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentUse {
    pub quarantined: bool,
    pub stopped: bool,
    pub package_handler_idle: bool,
}

/// A pending system package handler callback. Hibernation is checked on
/// dispatch, so enqueueing alone never changes the package's state.
#[derive(Clone, Debug)]
pub struct HibernationCheck {
    pub package: String,
    pub user_id: u32,
    pub when_ms: u64,
}

/// First execution on an existing process. No previously running or bound
/// services, no background start privileges and no other executing service.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionPolicy {
    pub host_killed: bool,
    pub anr_timer_service: bool,
    pub activity_handler_idle: bool,
    pub lru: Option<ServiceLru>,
}

/// First foreground execution, before scheduling the guest service callback.
/// Execution accounting starts before the timeout and nesting increment.
#[derive(Clone, Debug)]
pub struct CreateExecution {
    pub process_state_on_request: i32,
    pub restart_uptime_ms: u64,
    pub executing: AccountingPeriod,
    pub execute_fg: bool,
    pub timeout: Option<ServiceTimeout>,
    pub execute_nesting: i32,
    pub executing_start_ms: Option<u64>,
    pub lru: Option<ServiceLru>,
}

/// A message pending on the system activity manager handler, keyed by the
/// hosting process. It is never inserted into the application's main queue.
#[derive(Clone, Debug)]
pub struct ServiceTimeout {
    pub what: i32,
    pub when_ms: u64,
}

/// Guest LRU state for a single listed process. The activity predicate
/// includes recent tasks, client activities and treatment as an activity.
/// Both partition boundaries are indices into the one-element list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceLru {
    pub has_activity: bool,
    pub service_start: u32,
    pub activity_start: u32,
    pub sequence: i32,
    pub process_sequence: i32,
    pub last_activity_uptime_ms: u64,
}
