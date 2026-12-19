//! ActiveServices.java:1525–1536,5740–5816. One first same-package
//! service request. An already running caller does not set ServiceRecord.app.
mod component;
mod execution;
use super::{field, invalid, start::unsupported, Engine, Error, Value};
use crate::java::{bootstrap::trace, system_clock};
use crate::service_start::BringUp;

// Android 16 ApplicationInfo.java:393,856,2774–2784.
fn snapshot(flags: i32, extended: i32) -> BringUp {
    BringUp {
        was_stopped: flags & (1 << 21) != 0,
        first_launch: extended & (1 << 6) != 0,
        start_elapsed_ns: None,
        hibernation_check: None,
        candidate: None,
    }
}

pub(super) fn start(e: &mut Engine) -> Result<u64, Error> {
    // ServiceRecord.java:150,156,1153. This record has never been hosted,
    // delayed or scheduled for restart. appInfo is the resolved service's.
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let user_started = local.policy.as_ref().ok_or_else(invalid)?.user_started;
    let pending = local
        .pending
        .as_ref()
        .filter(|p| p.battery_start.is_some() && p.host.is_none() && p.bring_up.is_none())
        .ok_or_else(invalid)?;
    let app = field(
        e,
        pending.service_info,
        "android/content/pm/ComponentInfo",
        "applicationInfo",
        "Landroid/content/pm/ApplicationInfo;",
    )?;
    let flag = |name: &str| match e.java_instances.values.get(&app).and_then(|o| {
        o.fields.get(&(
            "android/content/pm/ApplicationInfo".into(),
            name.into(),
            "I".into(),
        ))
    }) {
        Some(&Value::Int(v)) => Ok(v),
        _ => Err(invalid()),
    };
    let state = snapshot(flag("flags")?, flag("privateFlagsExt")?);
    e.java_methods
        .local_activity
        .as_mut()
        .and_then(|local| local.pending.as_mut())
        .ok_or_else(invalid)?
        .bring_up = Some(state);
    if trace::activity_manager_enabled(e)? {
        return Err(unsupported(
            "activity manager tracing for bringUpServiceLocked",
        ));
    }
    let start = system_clock::sample_engine(e, "elapsedRealtimeNanos")?;
    e.java_methods
        .local_activity
        .as_mut()
        .and_then(|local| local.pending.as_mut())
        .and_then(|p| p.bring_up.as_mut())
        .ok_or_else(invalid)?
        .start_elapsed_ns = Some(start);

    // UserController.java:2948–2952. An existing user can still be stopped.
    match user_started {
        None => {
            return Err(Error::DeviceProfile(
                "missing service started-user state".into(),
            ))
        }
        Some(false) => return Err(unsupported("bringDownServiceLocked for stopped user")),
        Some(true) => {}
    }
    // ActiveServices.java:5065,5803–5815. The verified calling package
    // equals the service package, so no cross-package usage event is posted.
    component::notify(e)?;
    component::lookup(e, app)
}

#[test]
fn stopped_and_never_launched_are_independent_fields() {
    for (flags, extended, stopped, first) in [
        (1 << 21, 0, true, false),
        (0, 1 << 6, false, true),
        (1 << 6, 1 << 21, false, false),
        (-1, -1, true, true),
    ] {
        let state = snapshot(flags, extended);
        assert_eq!((state.was_stopped, state.first_launch), (stopped, first));
    }
}
