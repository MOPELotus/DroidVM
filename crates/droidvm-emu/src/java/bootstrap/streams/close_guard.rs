//! Android 16 CloseGuard.java:127–138,154–156,241,256–258,273–301,312–319.
//! SQLiteDatabase.java:141,1188–1193 gets a guard during construction, but
//! only opens it after the connection pool has been opened successfully.
use super::{assign, construct, throwable, Value, GUARD, OBJ};
use crate::java::{
    fields::{self, Operand},
    instances::Construction,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

const INFO: &str = "closerNameOrAllocationInfo";
const TRACKER: &str = "Ldalvik/system/CloseGuard$Tracker;";

pub(in crate::java) fn get(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[GUARD], |_, _, _| Ok(()))
}

fn info(e: &Engine, id: u64) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .filter(|obj| obj.class == GUARD && obj.construction == Construction::Complete)
        .and_then(|obj| obj.fields.get(&(GUARD.into(), INFO.into(), OBJ.into())))
    {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(Error::InvalidJavaObject(
            "expected a constructed CloseGuard".into(),
        )),
    }
}

fn setting(e: &mut Engine, name: &str, ty: &str, kind: u8) -> Result<Operand, Error> {
    let field = MemberReference {
        owner: format!("L{GUARD};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    fields::read(e, GUARD, &field, kind)
}

fn has_tracker(e: &mut Engine) -> Result<bool, Error> {
    match setting(e, "currentTracker", TRACKER, 2)? {
        Operand::Reference(id) => Ok(id != 0),
        _ => Err(Error::InvalidJavaField("invalid CloseGuard tracker".into())),
    }
}

pub(in crate::java) fn open(e: &mut Engine, guard: u64, closer: u64) -> Result<(), Error> {
    info(e, guard)?;
    if closer == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, "closer == null")?,
        });
    }
    let name = strings::contents(e, closer)?;
    match setting(e, "stackAndTrackingEnabled", "Z", 3)? {
        Operand::Word(0) => return assign(e, guard, GUARD, INFO, OBJ, Value::Reference(closer)),
        Operand::Word(1) => {}
        _ => return Err(Error::InvalidJavaField("invalid CloseGuard mode".into())),
    }
    let tracked = has_tracker(e)?;
    let mut units: Vec<_> = "Explicit termination method '".encode_utf16().collect();
    units.extend_from_slice(&name);
    units.extend("' not called".encode_utf16());
    let message = e.new_utf16_string(&units)?;
    let stack = throwable::construct_native(
        e,
        "java/lang/Throwable",
        throwable::Message::Reference(message),
    )?;
    assign(e, guard, GUARD, INFO, OBJ, Value::Reference(stack))?;
    if tracked {
        // The trace is assigned before the optional tracker callback (lines 289–292).
        return Err(Error::JavaLinkingUnavailable(
            "CloseGuard.Tracker.open".into(),
        ));
    }
    Ok(())
}

pub(in crate::java) fn close(e: &mut Engine, guard: u64) -> Result<(), Error> {
    let current = info(e, guard)?;
    if has_tracker(e)? && current != 0 && crate::java::is_throwable(e, current)? {
        return Err(Error::JavaLinkingUnavailable(
            "CloseGuard.Tracker.close".into(),
        ));
    }
    assign(e, guard, GUARD, INFO, OBJ, Value::Reference(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::class_value::store, instances};
    fn enabled(e: &mut Engine, on: bool) {
        store(
            e,
            GUARD,
            "stackAndTrackingEnabled",
            "Z",
            Operand::Word(u32::from(on)),
        )
        .unwrap();
    }

    #[test]
    fn get_allocates_distinct_closed_guards_and_open_captures_the_exact_utf16_name() {
        let mut e = Engine::new().unwrap();
        let first = get(&mut e).unwrap();
        let second = get(&mut e).unwrap();
        assert_ne!(first, second);
        assert_eq!(info(&e, first).unwrap(), 0);
        let units = [0x61, 0, 0xd800, 0x62];
        let name = e.new_utf16_string(&units).unwrap();
        open(&mut e, first, name).unwrap();
        let stack = info(&e, first).unwrap();
        assert_eq!(info(&e, second).unwrap(), 0);
        assert_eq!(e.java_instances.values[&stack].class, "java/lang/Throwable");
        let message = throwable::message(&mut e, stack).unwrap();
        let expected: Vec<_> = "Explicit termination method '"
            .encode_utf16()
            .chain(units)
            .chain("' not called".encode_utf16())
            .collect();
        assert_eq!(strings::contents(&e, message).unwrap().as_ref(), expected);
        let slot = ("java/lang/Throwable".into(), "backtrace".into(), OBJ.into());
        assert!(
            matches!(e.java_instances.values[&stack].fields[&slot],Value::Reference(trace) if trace!=0)
        );
        open(&mut e, first, name).unwrap();
        assert_ne!(info(&e, first).unwrap(), stack);
        close(&mut e, first).unwrap();
        close(&mut e, first).unwrap();
        assert_eq!(info(&e, first).unwrap(), 0);
        assert_eq!(crate::jni::pending(&e), None);
    }

    #[test]
    fn disabled_tracking_retains_closer_identity_and_still_checks_arguments() {
        let mut e = Engine::new().unwrap();
        let guard = get(&mut e).unwrap();
        let name = e.new_string("release").unwrap();
        enabled(&mut e, false);
        open(&mut e, guard, name).unwrap();
        assert_eq!(info(&e, guard).unwrap(), name);
        let Err(Error::UncaughtJavaException { object }) = open(&mut e, guard, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        let message = throwable::message(&mut e, object).unwrap();
        assert!(strings::contents(&e, message)
            .unwrap()
            .iter()
            .copied()
            .eq("closer == null".encode_utf16()));
        assert!(open(&mut e, guard, guard).is_err());
        assert_eq!(info(&e, guard).unwrap(), name);
        let raw = instances::allocate(&mut e, GUARD, "Ldalvik/system/CloseGuard;").unwrap();
        for id in [raw, 0, name] {
            assert!(open(&mut e, id, name).is_err());
            assert!(close(&mut e, id).is_err());
        }
        enabled(&mut e, true);
        open(&mut e, guard, name).unwrap();
        assert_ne!(info(&e, guard).unwrap(), name);
    }

    #[test]
    fn custom_tracker_calls_fail_at_the_callback_boundary() {
        let mut e = Engine::new().unwrap();
        let guard = get(&mut e).unwrap();
        let name = e.new_string("release").unwrap();
        // Inject a non-null tracker slot. No callback is available in the VM.
        e.java_methods
            .classes
            .get_mut(GUARD)
            .unwrap()
            .fields
            .insert(
                ("currentTracker".into(), TRACKER.into()),
                Value::Reference(guard),
            );
        enabled(&mut e, false);
        open(&mut e, guard, name).unwrap();
        assert_eq!(info(&e, guard).unwrap(), name);
        close(&mut e, guard).unwrap();
        enabled(&mut e, true);
        assert!(
            matches!(open(&mut e,guard,name),Err(Error::JavaLinkingUnavailable(reason)) if reason=="CloseGuard.Tracker.open")
        );
        let stack = info(&e, guard).unwrap();
        assert!(crate::java::is_throwable(&mut e, stack).unwrap());
        assert!(
            matches!(close(&mut e,guard),Err(Error::JavaLinkingUnavailable(reason)) if reason=="CloseGuard.Tracker.close")
        );
        assert_eq!(info(&e, guard).unwrap(), stack);
    }
}
