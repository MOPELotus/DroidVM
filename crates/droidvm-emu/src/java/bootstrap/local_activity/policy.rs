//! Android 16 ActiveServices.java:985–1158,1188–1238,8415–8427,8743–8755.
//! This narrow path needs no exemptions: the active UID and its calling
//! process are both explicitly TOP. Other states need further policy.
use super::start::unsupported;
use super::{construct, invalid, process, Engine, Error, Process, Value};
use crate::java::{constructors::assign, system_clock};
use crate::service_start::{PendingStart, StartItem, StartOp, StartPolicy};

// ActivityManager.java:769 and ProcessStateEnum.aidl:36.
const TOP: i32 = 2;

impl Engine {
    /// Bind a service-specific guest policy to the published process once.
    pub fn configure_local_service_start(&mut self, policy: StartPolicy) -> Result<(), Error> {
        let caller = process(self)?;
        let local = self
            .java_methods
            .local_activity
            .as_mut()
            .ok_or_else(invalid)?;
        if local.policy.is_some()
            || local.registry.process() != &caller
            || policy.caller.uid != caller.uid
            || !caller
                .package
                .iter()
                .copied()
                .eq(policy.caller.package.encode_utf16())
            || policy.service.is_empty()
        {
            return Err(Error::DeviceProfile(
                "invalid or duplicate local service launch policy".into(),
            ));
        }
        local.policy = Some(policy);
        Ok(())
    }

    /// A queued start has not been delivered to an application thread.
    pub fn pending_service_start(&self) -> Option<&PendingStart> {
        self.java_methods.local_activity.as_ref()?.pending.as_ref()
    }
}

// ActiveServices.java:1077 and ComponentName.java:103–117. ContextImpl
// translates this marker back into a guest SecurityException.
fn denied(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &["android/content/ComponentName"], |e, id, owner| {
        for (name, text) in [
            ("mPackage", "!!"),
            ("mClass", "foreground not allowed as per app op"),
        ] {
            let string = e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())?;
            assign(
                e,
                id,
                owner,
                name,
                "Ljava/lang/String;",
                Value::Reference(string),
            )?;
        }
        Ok(())
    })
}

fn plain_intent(e: &Engine, intent: u64) -> Result<(), Error> {
    let obj = e
        .java_instances
        .values
        .get(&intent)
        .filter(|o| o.class == "android/content/Intent")
        .ok_or_else(invalid)?;
    for ((owner, name, ty), v) in &obj.fields {
        if owner != "android/content/Intent" {
            continue;
        }
        let expected = match name.as_str() {
            "mComponent" => continue,
            "mExtendedFlags" => Value::Int(4),
            "mContentUserHint" => Value::Int(-2),
            _ => Value::zero(ty)?,
        };
        if *v != expected {
            return Err(unsupported("a component-only prepared Intent"));
        }
    }
    Ok(())
}

pub(super) fn queue(
    e: &mut Engine,
    caller: Process,
    app: u64,
    class: String,
    info: u64,
    intent: u64,
) -> Result<u64, Error> {
    plain_intent(e, intent)?;
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    if local.pending.is_some() {
        return Err(unsupported("completion of the previous pending start"));
    }
    let policy = local
        .policy
        .as_ref()
        .filter(|p| p.service == class)
        .ok_or_else(|| {
            Error::DeviceProfile(format!("missing guest service launch policy for {class}"))
        })?;
    if policy.alias_count != 0 || policy.intent_firewall_service_rules != 0 {
        return Err(unsupported("empty aliases and service firewall rules"));
    }
    let state = &policy.caller;
    if !state.user_exists
        || !state.uid_active
        || state.uid_state != TOP
        || state.process_state != TOP
        || state.background_sched_group
    {
        return Err(unsupported(
            "an active TOP caller in a foreground scheduling group",
        ));
    }
    match policy.start_foreground_op {
        StartOp::Errored => return denied(e),
        StartOp::Ignored => return Err(unsupported("AppOps downgrade to background start")),
        StartOp::Allowed | StartOp::Default => {}
    }
    let sdk = e.java_instances.values[&app].fields.get(&(
        "android/content/pm/ApplicationInfo".into(),
        "targetSdkVersion".into(),
        "I".into(),
    ));
    if !matches!(sdk,Some(Value::Int(level)) if *level>=26) {
        return Err(unsupported("foreground enforcement for target SDK 26+"));
    }
    if policy.package_frozen || policy.permissions_review_required {
        return Err(unsupported(
            "deferred bring-up for freeze or permission review",
        ));
    }
    let pending = PendingStart {
        service: class,
        service_info: info,
        last_activity_uptime_ms: system_clock::sample_engine(e, "uptimeMillis")?,
        start_requested: true,
        foreground_required: true,
        delayed_stop: false,
        call_start: false,
        stats: None,
        operation: None,
        statsd: None,
        battery_start: None,
        item: StartItem {
            id: 1,
            intent,
            caller,
            calling_process_state: state.process_state,
            task_removed: false,
            delivery_count: 0,
            done_executing_count: 0,
            delivered_time: 0,
        },
    };
    e.java_methods
        .local_activity
        .as_mut()
        .ok_or_else(invalid)?
        .pending = Some(pending);
    // ActivityManagerService.java:6503–6516 allows UI jobs for the TOP
    // reason. The next step needs process stats and active AppOps tracking.
    super::stats::record(e, app)?;
    super::app_ops::start(e)?;
    super::stats::set_started(e)?;
    super::statsd::write_start(e)?;
    super::battery::note_start_running(e)?;
    Err(unsupported(
        "ActiveServices.bringUpServiceLocked after BatteryStatsService.noteServiceStartRunning",
    ))
}
