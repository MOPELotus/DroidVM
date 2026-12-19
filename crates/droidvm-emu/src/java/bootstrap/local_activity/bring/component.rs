//! Android 16 ActiveServices.java:5811–5845,5941–5954,5970–5976.
//! First same-package start in the installed non-isolated process.
use super::{invalid, system_clock, unsupported, BringUp, Engine, Error};
use crate::service_start::HibernationCheck;

fn state(e: &mut Engine) -> Result<&mut BringUp, Error> {
    e.java_methods
        .local_activity
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .and_then(|p| p.bring_up.as_mut())
        .filter(|s| s.start_elapsed_ns.is_some())
        .ok_or_else(invalid)
}

// PackageManagerService.java:4736–4755,4650–4710. The installed package
// exists for this user. Even if already unstopped, the system handler
// receives an asynchronous check. No package mutation or broadcast here.
pub(super) fn notify(e: &mut Engine) -> Result<(), Error> {
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let policy = local.policy.as_ref().ok_or_else(invalid)?;
    let Some(input) = policy.component_use else {
        return Err(unsupported("PackageManagerInternal.notifyComponentUsed"));
    };
    if input.quarantined {
        return Err(unsupported("quarantined package logging"));
    }
    if input.stopped {
        return Err(unsupported("package unstop and restriction persistence"));
    }
    if !input.package_handler_idle {
        return Err(unsupported("non-idle package manager handler"));
    }
    let check = HibernationCheck {
        package: policy.caller.package.clone(),
        user_id: policy.caller.uid / 100_000,
        when_ms: system_clock::sample_engine(e, "uptimeMillis")?,
    };
    state(e)?.hibernation_check = Some(check);
    Ok(())
}

pub(super) fn lookup(e: &mut Engine, app: u64) -> Result<u64, Error> {
    let candidate = super::super::process(e)?;
    let local = e.java_methods.local_activity.as_ref().ok_or_else(invalid)?;
    let pending = local.pending.as_ref().ok_or_else(invalid)?;
    let waiting = local
        .policy
        .as_ref()
        .ok_or_else(invalid)?
        .pending_finish_attach;
    // The only process under this UID is the bound caller. Validate both
    // the published thread and the resolved component's exact process name.
    if candidate != pending.item.caller || candidate.thread == 0 || candidate.pid == 0 {
        return Err(invalid());
    }
    e.validate_scheduled_service_info(app, pending.service_info)?;
    if state(e)?.hibernation_check.is_none() {
        return Err(invalid());
    }
    state(e)?.candidate = Some(candidate);
    // ActivityThread.java:7830,7870 and ActivityManagerService.java:4808,
    // 4835–4837,4898. ProcessRecord.java:846–848 requires a ready thread.
    // For the primary package addPackage is a no-op (632,1431–1453).
    match waiting {
        None => Err(Error::DeviceProfile(
            "missing pending finish attach state".into(),
        )),
        Some(true) => Err(unsupported(
            "tempAllowlistUidLocked before pending services",
        )),
        Some(false) => Err(unsupported("realStartServiceLocked for ready process")),
    }
}
